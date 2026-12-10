use super::*;

/// Whether a `matchMedia` query matches this document's device context: the
/// viewport it was laid out for and the host's colour-scheme preference.
fn media_query_matches(state: &WebState, query: &str) -> bool {
    let (width, height) = state.viewport.get();
    let mut ctx = swiftforge_css::MediaContext::screen(width, height);
    ctx.prefers_dark = state.prefers_dark.get();
    swiftforge_css::media_query_matches(query, &ctx)
}

impl WebContext {
    /// Set the network fetcher used for on-demand module loading.
    pub fn set_fetcher(&self, f: Rc<dyn swiftforge_net::Fetcher>) {
        *self.state.fetcher.borrow_mut() = Some(f);
    }

    /// Set the absolute URL of the loaded document (for resolving relative
    /// `fetch()` / import specifiers against the page origin) and populate
    /// `window.location` (href/pathname/search/hash) from it.
    pub fn set_page_url(&self, url: String) {
        set_document_url(&self.state, &url);
    }

    /// Tell the document which colour scheme the host uses. The page's CSS
    /// cascade reads the same value from its `InteractivePage`, so `@media`
    /// and `matchMedia` answer alike.
    pub fn set_prefers_dark(&self, dark: bool) {
        self.state.prefers_dark.set(dark);
    }

    /// Adopt the document's `Referrer-Policy` for `fetch`. Without one the
    /// engine default applies (`strict-origin-when-cross-origin`).
    pub fn set_referrer_policy(&self, policy: swiftforge_origin::ReferrerPolicy) {
        *self.state.referrer_policy.borrow_mut() = Some(policy);
    }

    /// Register a source map for a module URL.
    pub fn set_sourcemap(&self, url: String, sm: crate::sourcemap::SourceMap) {
        self.state.sourcemaps.borrow_mut().insert(url, sm);
    }

    /// Create a new context over an empty document.
    pub fn new() -> (WebContext, Value) {
        let dom = Rc::new(RefCell::new(Document::new()));
        Self::new_with_state(dom)
    }

    /// Create a context over a pre-built document.
    pub fn new_with_dom(dom: Rc<RefCell<Document>>) -> WebContext {
        Self::new_with_state(dom).0
    }

    pub(crate) fn new_with_state(dom: Rc<RefCell<Document>>) -> (WebContext, Value) {
        let documents: DocRegistry = Rc::new(RefCell::new(vec![dom.clone()]));
        // One canvas registry per document set: `from_state` hands the same one
        // to every context built over this state, so a canvas the interpreter
        // drew into is the one the host reads back.
        let canvases = Rc::new(RefCell::new(crate::dom::CanvasRegistry::new()));
        let state = Rc::new(WebState {
            dom: dom.clone(),
            canvases: canvases.clone(),
            timers: RefCell::new(TimerQueue::new()),
            handlers: RefCell::new(Vec::new()),
            handler_props: RefCell::new(Vec::new()),
            custom_elements: RefCell::new(std::collections::HashMap::new()),
            shadow_roots: RefCell::new(std::collections::HashMap::new()),
            custom_instances: RefCell::new(std::collections::HashMap::new()),
            upgrade_pending: std::cell::Cell::new(false),
            upgrade_queue: RefCell::new(Vec::new()),
            active_doc: std::cell::Cell::new(0),
            console: RefCell::new(Vec::new()),
            modules: RefCell::new(std::collections::HashMap::new()),
            fetcher: RefCell::new(None),
            sourcemaps: RefCell::new(std::collections::HashMap::new()),
            window_handlers: RefCell::new(Vec::new()),
            documents: documents.clone(),
            frames: RefCell::new(std::collections::HashMap::new()),
            child_loops: RefCell::new(Vec::new()),
            mirror_root: RefCell::new(".".to_string()),
            page_url: RefCell::new(String::new()),
            connect_policy: RefCell::new(None),
            document_origin: RefCell::new(None),
            referrer_policy: RefCell::new(None),
            location_obj: RefCell::new(None),
            pending_navigation: RefCell::new(None),
            perf_start: std::time::Instant::now(),
            pump_budget: std::cell::Cell::new(crate::eventloop::default_pump_budget()),
            pump_fires: std::cell::Cell::new(0),
            pump_slice: std::cell::Cell::new(None),
            child_step_budget: std::cell::Cell::new(2_000_000),
            current_script: std::cell::Cell::new(None),
            history_len: std::cell::Cell::new(1),
            history_obj: RefCell::new(None),
            history_state: RefCell::new(Value::Null),
            window: RefCell::new(None),
            observers: RefCell::new(crate::observers::ObserverRegistry::default()),
            layout: RefCell::new(None),
            viewport: std::cell::Cell::new((0.0, 0.0)),
            prefers_dark: std::cell::Cell::new(false),
            selection: RefCell::new(std::collections::HashMap::new()),
            permissions: RefCell::new(crate::permissions::Permissions::default()),
        });
        let ctx = WebContext {
            state: state.clone(),
            dom_handle: DOMHandle::with_docs_and_canvases(documents, dom, canvases),
        };
        (ctx, Value::Undefined)
    }

    /// Build a context sharing an existing state.
    pub fn from_state(state: Rc<WebState>) -> WebContext {
        WebContext {
            dom_handle: DOMHandle::with_docs_and_canvases(
                state.documents.clone(),
                state.dom.clone(),
                state.canvases.clone(),
            ),
            state,
        }
    }

    pub(crate) fn dom_handle(&self) -> &DOMHandle {
        &self.dom_handle
    }

    /// The main window value.
    pub fn window_value(&self) -> Value {
        self.state
            .window
            .borrow()
            .clone()
            .unwrap_or_else(Value::object)
    }

    /// Wrap a node in its document.
    pub fn wrap(&self, doc_key: usize, node: NodeId) -> Value {
        wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, node)
    }

    /// Install global bindings into `interp`.
    pub fn install_globals(&self, interp: &mut Interpreter) {
        let global = interp.global();
        let _document = bind_dom(&self.state.dom, &global);

        // console
        let console = Value::Object(Rc::new(RefCell::new(Object::new("Object"))));
        let state = self.state.clone();
        // log/error/warn/info/debug all capture into the ring buffer, prefixed
        // with their level. Capturing error/warn is essential for diagnosing
        // framework code (e.g. React reports caught render errors via
        // console.error) without patching the bundle and shifting offsets.
        for m in ["log", "error", "warn", "info", "debug"] {
            let state = state.clone();
            console.as_object().borrow_mut().set(
                m,
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                    let parts: Vec<String> = args.iter().map(console_arg).collect();
                    let prefix = if m == "log" {
                        String::new()
                    } else {
                        format!("[{m}] ")
                    };
                    state
                        .console
                        .borrow_mut()
                        .push(format!("{prefix}{}", parts.join(" ")));
                    Ok(Value::Undefined)
                })))),
            );
        }
        // `console.assert(cond, ...)`: pages carry these as debug checks and a
        // missing method is a crash, not a silent no-op. A falsy condition
        // records the failure in the same ring buffer as `console.error`.
        let assert_state = self.state.clone();
        console.as_object().borrow_mut().set(
            "assert",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                if args.first().map(|v| !v.is_truthy()).unwrap_or(true) {
                    let mut parts = vec!["Assertion failed".to_string()];
                    parts.extend(args.iter().skip(1).map(console_arg));
                    assert_state
                        .console
                        .borrow_mut()
                        .push(format!("[assert] {}", parts.join(" ")));
                }
                Ok(Value::Undefined)
            })))),
        );
        global.borrow_mut().define("console".to_string(), console);

        // IntersectionObserver / ResizeObserver, flushed by the event loop
        // after every pump (geometry from a real style + layout pass).
        crate::observers::install(interp, &state);

        // Web Audio: `AudioContext` and its oscillator/gain/analyser graph.
        crate::media::install(&global, &state);

        // window
        let window = Value::object();
        window
            .as_object()
            .borrow_mut()
            .set("__isWindow", Value::Bool(true));
        let win_loc = Value::object();
        win_loc
            .as_object()
            .borrow_mut()
            .set("hash", Value::string(""));
        win_loc
            .as_object()
            .borrow_mut()
            .set("href", Value::string(""));
        win_loc
            .as_object()
            .borrow_mut()
            .set("pathname", Value::string("/"));
        win_loc
            .as_object()
            .borrow_mut()
            .set("search", Value::string(""));
        // Present from the start, as in a browser, so code that reads them
        // before the URL is known does not see `undefined`.
        for (k, v) in [
            ("protocol", ""),
            ("host", ""),
            ("hostname", ""),
            ("port", ""),
            ("origin", "null"),
        ] {
            win_loc
                .as_object()
                .borrow_mut()
                .set(k, Value::string(v));
        }
        // `location.assign`/`replace`/`reload`: the document asks to navigate,
        // and the embedder (the browser's frame loader) loads the new document.
        // `location.href = …` goes through `set_prop`, which recognises this very
        // object and records the same request.
        for method in ["assign", "replace"] {
            let state = self.state.clone();
            win_loc.as_object().borrow_mut().set(
                method,
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                    if let Some(url) = args.first() {
                        *state.pending_navigation.borrow_mut() =
                            Some(NavigationRequest::get(url.to_string()));
                    }
                    Ok(Value::Undefined)
                })))),
            );
        }
        let state = self.state.clone();
        win_loc.as_object().borrow_mut().set(
            "reload",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                let current = state.page_url.borrow().clone();
                *state.pending_navigation.borrow_mut() = Some(NavigationRequest::get(current));
                Ok(Value::Undefined)
            })))),
        );
        mark_location(&win_loc, &window);
        *self.state.location_obj.borrow_mut() = Some(win_loc.clone());
        window.as_object().borrow_mut().set("location", win_loc);
        // Handler attributes exist before the page assigns them; feature
        // detection (`'onhashchange' in window`) depends on it.
        install_window_event_handlers(&window);
        window
            .as_object()
            .borrow_mut()
            .set("defaultView", window.clone());
        window
            .as_object()
            .borrow_mut()
            .set("screenX", Value::Number(0.0));
        window
            .as_object()
            .borrow_mut()
            .set("screenY", Value::Number(0.0));
        // window.history
        //
        // `pushState`/`replaceState` are what client-side routers live on: they
        // move the document's URL — and with it `location` reads and every
        // relative resolution — without loading a document, and carry an opaque
        // state. They stay inside the document's origin: a page must not be able
        // to dress itself up as another site.
        let history = Value::object();
        let state = self.state.clone();
        let target = history.clone();
        history.as_object().borrow_mut().set(
            "pushState",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                push_state(&state, &target, &args, false)
            })))),
        );
        let state = self.state.clone();
        let target = history.clone();
        history.as_object().borrow_mut().set(
            "replaceState",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                push_state(&state, &target, &args, true)
            })))),
        );
        // `back`/`forward`/`go` walk session history, which the embedder owns:
        // they stay inert here rather than pretending to move.
        for method in ["back", "forward", "go"] {
            history.as_object().borrow_mut().set(
                method,
                Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                    Ok(Value::Undefined)
                })))),
            );
        }
        history
            .as_object()
            .borrow_mut()
            .set("length", Value::Number(1.0));
        history.as_object().borrow_mut().set("state", Value::Null);
        *self.state.history_obj.borrow_mut() = Some(history.clone());
        window
            .as_object()
            .borrow_mut()
            .set("history", history.clone());
        // Bundles address `history` bare (`history.replaceState = …`), so the
        // object has to be a global binding as well as a `window` property.
        global
            .borrow_mut()
            .define("history".to_string(), history);
        // window.addEventListener
        let state = self.state.clone();
        window.as_object().borrow_mut().set(
            "addEventListener",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |_i, _t, args| {
                    let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                    let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                    state.window_handlers.borrow_mut().push((ty, cb));
                    Ok(Value::Undefined)
                },
            )))),
        );
        // Window is an EventTarget for document-level events (DOMContentLoaded,
        // load): removals are real, and `dispatchEvent` reaches the same list the
        // page fires, so both halves are observable from a script.
        let state = self.state.clone();
        window.as_object().borrow_mut().set(
            "removeEventListener",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |_i, _t, args| {
                    let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                    let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                    state
                        .window_handlers
                        .borrow_mut()
                        .retain(|(t, h)| !(t == &ty && values_match(h, &cb)));
                    Ok(Value::Undefined)
                },
            )))),
        );
        let state = self.state.clone();
        let window_for_dispatch = window.clone();
        window.as_object().borrow_mut().set(
            "dispatchEvent",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |it, _t, args| {
                    let ev = args.first().cloned().unwrap_or(Value::Undefined);
                    let ty = match &ev {
                        Value::Object(o) => o
                            .borrow()
                            .get("type")
                            .map(|v| v.to_string())
                            .unwrap_or_default(),
                        v => v.to_string(),
                    };
                    // The window is a one-node target: it is both the target
                    // and the current target, at phase 2 (AT_TARGET), and its
                    // composed path is itself. It keeps its own simple handler
                    // list (the page fires `DOMContentLoaded`/`load` from it),
                    // so `once`/`passive` are not honoured here.
                    let window = window_for_dispatch.clone();
                    if let Value::Object(o) = &ev {
                        let mut b = o.borrow_mut();
                        b.set("target", window.clone());
                        b.set("currentTarget", window.clone());
                        b.set("eventPhase", Value::Number(2.0));
                        b.set("__path", Value::array(vec![window.clone()]));
                    }
                    let handlers: Vec<Value> = state
                        .window_handlers
                        .borrow()
                        .iter()
                        .filter(|(t, _)| t == &ty)
                        .map(|(_, cb)| cb.clone())
                        .collect();
                    for h in handlers {
                        it.invoke(window.clone(), h, vec![ev.clone()])?;
                    }
                    if let Value::Object(o) = &ev {
                        let mut b = o.borrow_mut();
                        b.set("eventPhase", Value::Number(0.0));
                        b.set("currentTarget", Value::Null);
                        b.set("__path", Value::array(Vec::new()));
                    }
                    // `dispatchEvent` answers the inverse of `defaultPrevented`.
                    let prevented = match &ev {
                        Value::Object(o) => o
                            .borrow()
                            .get("defaultPrevented")
                            .map(|v| v.is_truthy())
                            .unwrap_or(false),
                        _ => false,
                    };
                    Ok(Value::Bool(!prevented))
                },
            )))),
        );
        // requestAnimationFrame / cancelAnimationFrame on window too.
        let state = self.state.clone();
        window.as_object().borrow_mut().set(
            "requestAnimationFrame",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |_i, _t, args| {
                    let cb = args.first().cloned().unwrap_or(Value::Undefined);
                    let id = state.timers.borrow_mut().schedule_raf(cb);
                    Ok(Value::Number(id as f64))
                },
            )))),
        );
        window.as_object().borrow_mut().set(
            "cancelAnimationFrame",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined),
            )))),
        );
        window.as_object().borrow_mut().set(
            "setTimeout",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined),
            )))),
        );
        // `Range`/`Selection`: ranges read the DOM the page already has (no
        // layout, no rects), and the Selection is built on first use and kept by
        // the state, so `document.getSelection()` and `window.getSelection()`
        // return the same object, as a browser does.
        let selection_state = self.state.clone();
        let selection_handle = self.dom_handle.clone();
        window.as_object().borrow_mut().set(
            "getSelection",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                Ok(crate::selection::current_selection(
                    &selection_handle,
                    &selection_state,
                    0,
                ))
            })))),
        );
        *self.state.window.borrow_mut() = Some(window.clone());
        global
            .borrow_mut()
            .define("window".to_string(), window.clone());

        // reportError: browsers expose it, and React routes recoverable
        // hydration errors through it. Without it those errors vanish and the
        // only trace left is the generic "error #423" fallback.
        let state = self.state.clone();
        let report_error =
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let v = args.first().cloned().unwrap_or(Value::Undefined);
                let desc = match &v {
                    Value::Object(o) => {
                        let b = o.borrow();
                        let name = b.get("name").map(|x| x.to_string()).unwrap_or_default();
                        let msg = b.get("message").map(|x| x.to_string()).unwrap_or_default();
                        let stack = b.get("stack").map(|x| x.to_string()).unwrap_or_default();
                        drop(b);
                        if stack.is_empty() {
                            format!("{name}: {msg}")
                        } else {
                            format!("{name}: {msg}\n{stack}")
                        }
                    }
                    other => other.to_string(),
                };
                state
                    .console
                    .borrow_mut()
                    .push(format!("[reportError] {desc}"));
                Ok(Value::Undefined)
            }))));
        global
            .borrow_mut()
            .define("reportError".to_string(), report_error.clone());
        window
            .as_object()
            .borrow_mut()
            .set("reportError", report_error);
        global
            .borrow_mut()
            .define("globalThis".to_string(), window.clone());
        // `global` is a non-standard alias many bundles expect (Node-style).
        global
            .borrow_mut()
            .define("global".to_string(), window.clone());

        // fetch: minimal synchronous fetch returning a resolved Promise.
        let state = self.state.clone();
        // The document whose scripts get this `fetch`: a frame's relative
        // requests resolve against the frame's own URL, not the top page's.
        let fetch_doc = self.state.active_doc.get();
        let fetch_fn = Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let url = args.first().map(|v| v.to_string()).unwrap_or_default();
            let state = state.clone();
            // Resolve relative specifiers against the document origin so
            // client-side RPCs (e.g. TanStack Start /_serverFn/...) hit the
            // real server that served the page.
            let resolved = {
                let page = if fetch_doc == 0 {
                    state.page_url.borrow().clone()
                } else {
                    state
                        .frames
                        .borrow()
                        .values()
                        .find(|f| f.doc_key == fetch_doc)
                        // The frame's normalized path (hash/query stripped,
                        // trailing slash kept) is its base for relative fetch.
                        .map(|f| f.src.clone())
                        .unwrap_or_default()
                };
                resolve_against(&page, &url)
            };
            if std::env::var("SF_DEBUG_FETCH").is_ok() {
                eprintln!("FETCH url={:?} resolved={:?}", url, resolved);
            }
            // Mixed content: an https document may not reach http, whatever its
            // policy says.
            let mixed = {
                let page = state.page_url.borrow().clone();
                swiftforge_origin::is_mixed_content(&page, &resolved)
            };
            if mixed {
                state.console.borrow_mut().push(format!(
                    "Mixed content: blocked {resolved} (loaded by an https document)"
                ));
            }
            // `connect-src`: a refused destination is never contacted at all.
            let refused_by_csp = {
                let policy = state.connect_policy.borrow().clone();
                match policy {
                    Some(policy) => {
                        let page = state.page_url.borrow().clone();
                        if policy.allows_url(&resolved, &page) {
                            false
                        } else {
                            state
                                .console
                                .borrow_mut()
                                .push(format!("CSP: fetch blocked by connect-src ({resolved})"));
                            true
                        }
                    }
                    None => false,
                }
            };
            // `fetch(url, init)`: the page picks a method, a body and a few
            // headers. Identity headers stay the engine's.
            let (method, body_bytes, script_headers) = fetch_init(args.get(1));
            let (status, text, ok, blocked) = if mixed {
                (0u16, String::new(), false, true)
            } else if refused_by_csp {
                (0u16, String::new(), false, true)
            } else if resolved.starts_with("http://") || resolved.starts_with("https://") {
                // The engine supplies identity headers; page script cannot.
                // Use the host's fetcher when one was installed (tests, hosts
                // with a custom transport); otherwise the built-in HTTP client.
                let fetcher: Rc<dyn swiftforge_net::Fetcher> = state
                    .fetcher
                    .borrow()
                    .clone()
                    .unwrap_or_else(|| Rc::new(swiftforge_net::UreqFetcher::new()));
                let doc_origin = state.document_origin.borrow().clone();
                // CORS preflight: a non-simple method across origins is asked for
                // first, and the real request is not sent until the answer allows
                // it.
                let mut refusal: Option<String> = None;
                let unsafe_headers = unsafe_request_headers(&script_headers);
                if is_cross_origin(doc_origin.as_ref(), &resolved)
                    && (!method.is_simple() || !unsafe_headers.is_empty())
                {
                    let mut preflight = swiftforge_net::FetchRequest::new(
                        resolved.clone(),
                        swiftforge_net::Method::Options,
                    );
                    if let Some(origin) = doc_origin.clone() {
                        preflight = preflight.with_origin(origin);
                    }
                    preflight.extra_headers.push((
                        "access-control-request-method".to_string(),
                        method.as_str().to_string(),
                    ));
                    if !unsafe_headers.is_empty() {
                        preflight.extra_headers.push((
                            "access-control-request-headers".to_string(),
                            unsafe_headers.join(", "),
                        ));
                    }
                    match swiftforge_net::Fetcher::fetch_request(&*fetcher, &preflight) {
                        Ok(resp) => {
                            refusal = preflight_refusal(
                                &resp,
                                doc_origin.as_ref(),
                                &method,
                                &unsafe_headers,
                            )
                        }
                        Err(e) => refusal = Some(format!("preflight failed: {e}")),
                    }
                }
                if let Some(why) = refusal {
                    state.console.borrow_mut().push(format!(
                        "CORS: preflight for {} {resolved} blocked ({why})",
                        method.as_str()
                    ));
                    (0u16, String::new(), false, true)
                } else {
                    let mut req =
                        swiftforge_net::FetchRequest::new(resolved.clone(), method.clone());
                    if let Some(body) = body_bytes {
                        req.body = Some(body);
                        // A `content-type` the page set wins over the default.
                        if !script_headers
                            .iter()
                            .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
                        {
                            req.content_type = Some("text/plain;charset=UTF-8".to_string());
                        }
                    }
                    req.extra_headers.extend(script_headers);
                    if let Some(origin) = doc_origin.clone() {
                        req = req.with_origin(origin);
                    }
                    if let Some(referrer) = swiftforge_origin::referrer_for_policy(
                        state.referrer_policy.borrow().unwrap_or_default(),
                        &state.page_url.borrow(),
                        &resolved,
                    ) {
                        req = req.with_referer(referrer);
                    }
                    match swiftforge_net::Fetcher::fetch_request(&*fetcher, &req) {
                        Ok(resp) => {
                            // CORS: a cross-origin response is readable only when
                            // it says so. Same-origin responses need no header.
                            if cors_allows(doc_origin.as_ref(), &resp.url, &resp.headers) {
                                let r = resp.into_resource();
                                (200u16, r.text(), true, false)
                            } else {
                                state.console.borrow_mut().push(format!(
                                    "CORS: fetch to {resolved} blocked (no matching Access-Control-Allow-Origin)"
                                ));
                                (0u16, String::new(), false, true)
                            }
                        }
                        Err(_) => (404u16, String::new(), false, false),
                    }
                }
            } else {
                let root = state.mirror_root.borrow().clone();
                let fetcher = swiftforge_net::FileFetcher::new(&root);
                match swiftforge_net::Fetcher::fetch(
                    &fetcher,
                    &resolved,
                    swiftforge_net::RedirectPolicy::default(),
                ) {
                    Ok(resp) => {
                        let r = resp.into_resource();
                        (200u16, r.text(), true, false)
                    }
                    Err(_) => (404u16, String::new(), false, false),
                }
            };
            let promise = it.new_promise();
            if blocked {
                // A blocked fetch is a rejected promise, not an empty response:
                // a page must not be able to read a cross-origin body by
                // ignoring the status.
                it.reject_promise(promise.clone(), Value::string("TypeError: Failed to fetch"))?;
                return Ok(Value::Promise(promise));
            }
            let resp = Value::object();
            resp.as_object().borrow_mut().set("ok", Value::Bool(ok));
            resp.as_object()
                .borrow_mut()
                .set("status", Value::Number(status as f64));
            resp.as_object()
                .borrow_mut()
                .set("url", Value::string(url.clone()));
            let text_c = text.clone();
            resp.as_object().borrow_mut().set(
                "text",
                Value::Function(Rc::new(Function::Native(Box::new(
                    move |interp, _t, _a| {
                        let p = interp.new_promise();
                        interp.resolve_promise(p.clone(), Value::string(text_c.clone()))?;
                        Ok(Value::Promise(p))
                    },
                )))),
            );
            let text_c = text.clone();
            resp.as_object().borrow_mut().set(
                "json",
                Value::Function(Rc::new(Function::Native(Box::new(
                    move |interp, _t, _a| {
                        let p = interp.new_promise();
                        interp.resolve_promise(p.clone(), Value::string(text_c.clone()))?;
                        Ok(Value::Promise(p))
                    },
                )))),
            );
            it.resolve_promise(promise.clone(), resp)?;
            Ok(Value::Promise(promise))
        }))));
        global.borrow_mut().define("fetch".to_string(), fetch_fn);
        // document.defaultView -> window
        _document
            .as_object()
            .borrow_mut()
            .set("defaultView", self.window_value());

        // Common DOM constructor globals.
        // Node constructor with constants - returns `this` to work with `super()` calls
        let node_ctor = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            // Return the `this` value (a[0] is not used; the interpreter passes `this` separately)
            // For constructor calls, the interpreter should pass the new instance as `this`
            // We return the `this` value which is the first element of args in some runtimes,
            // but here we need to return the receiver. The interpreter's `invoke` passes `this` as the first arg.
            // Actually, the native function signature is (interp, this, args). The `this` is the receiver.
            // We can't access `this` directly here, but the interpreter returns `this` if the function returns undefined.
            // Let's return undefined to let the interpreter use the receiver.
            Ok(Value::Undefined)
        }))));
        if let Value::Object(o) = &node_ctor {
            o.borrow_mut().set("ELEMENT_NODE", Value::Number(1.0));
            o.borrow_mut().set("ATTRIBUTE_NODE", Value::Number(2.0));
            o.borrow_mut().set("TEXT_NODE", Value::Number(3.0));
            o.borrow_mut().set("CDATA_SECTION_NODE", Value::Number(4.0));
            o.borrow_mut()
                .set("ENTITY_REFERENCE_NODE", Value::Number(5.0));
            o.borrow_mut().set("ENTITY_NODE", Value::Number(6.0));
            o.borrow_mut()
                .set("PROCESSING_INSTRUCTION_NODE", Value::Number(7.0));
            o.borrow_mut().set("COMMENT_NODE", Value::Number(8.0));
            o.borrow_mut().set("DOCUMENT_NODE", Value::Number(9.0));
            o.borrow_mut()
                .set("DOCUMENT_TYPE_NODE", Value::Number(10.0));
            o.borrow_mut()
                .set("DOCUMENT_FRAGMENT_NODE", Value::Number(11.0));
            o.borrow_mut().set("NOTATION_NODE", Value::Number(12.0));
            o.borrow_mut()
                .set("DOCUMENT_POSITION_DISCONNECTED", Value::Number(1.0));
            o.borrow_mut()
                .set("DOCUMENT_POSITION_PRECEDING", Value::Number(2.0));
            o.borrow_mut()
                .set("DOCUMENT_POSITION_FOLLOWING", Value::Number(4.0));
            o.borrow_mut()
                .set("DOCUMENT_POSITION_CONTAINS", Value::Number(8.0));
            o.borrow_mut()
                .set("DOCUMENT_POSITION_CONTAINED_BY", Value::Number(16.0));
            o.borrow_mut().set(
                "DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC",
                Value::Number(32.0),
            );
        }
        global.borrow_mut().define("Node".to_string(), node_ctor);

        // Element, HTMLElement - return `this` for `super()` calls
        for name in ["Element", "HTMLElement"] {
            let ctor = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                Ok(Value::Undefined)
            }))));
            global.borrow_mut().define(name.to_string(), ctor);
        }
        // `Element.prototype.attachShadow` must be a function: pages gate a
        // Shadow DOM app on `!!Element.prototype.attachShadow`, and the native
        // method is served per node, so the constructor's prototype has none.
        // The shim delegates to the node's own method, which the interpreter
        // resolves before it consults the prototype.
        if let Ok(prog) = swiftforge_js::parse(
            "Element.prototype.attachShadow=function(i){return this.attachShadow(i)};\
             HTMLElement.prototype.attachShadow=Element.prototype.attachShadow;\
             Node.prototype.__domNodeInterface=1;\
             Element.prototype.__domElementInterface=1;\
             HTMLElement.prototype.__domElementInterface=1;",
        ) {
            let _ = interp.run(&prog);
        }

        for name in [
            "NodeList",
            "HTMLCollection",
            "EventTarget",
            "Event",
            "CustomEvent",
            "KeyboardEvent",
            "MouseEvent",
            "WheelEvent",
            "FocusEvent",
            "InputEvent",
            // Feature detection reads `typeof PromiseRejectionEvent`: a page
            // that cannot report an unhandled rejection is taken for an old
            // engine, and core-js then replaces the native Promise.
            "PromiseRejectionEvent",
        ] {
            global
                .borrow_mut()
                .define(name.to_string(), event_ctor(name));
        }
        global
            .borrow_mut()
            .define("CustomEvent".to_string(), event_ctor("CustomEvent"));

        // AbortController / AbortSignal: used by fetch and router code to cancel
        // work. Self-contained (no DOM node machinery): listeners are stored in a
        // hidden `__l` array and invoked through the interpreter on abort().
        let make_signal = || {
            let sig = Value::object();
            {
                let o = sig.as_object();
                let mut b = o.borrow_mut();
                b.set("aborted", Value::Bool(false));
                b.set("reason", Value::Undefined);
                b.set("onabort", Value::Undefined);
                b.set("__l", Value::array(vec![]));
            }
            let sig_add = sig.clone();
            sig.as_object().borrow_mut().set(
                "addEventListener",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                    let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                    let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                    if ty == "abort" && matches!(cb, Value::Function(_)) {
                        sig_add
                            .as_object()
                            .borrow()
                            .get("__l")
                            .unwrap()
                            .as_object()
                            .borrow_mut()
                            .elements
                            .push(cb);
                    }
                    Ok(Value::Undefined)
                })))),
            );
            let sig_rm = sig.clone();
            sig.as_object().borrow_mut().set(
                "removeEventListener",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                    let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                    let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                    if ty == "abort" {
                        if let Some(Value::Object(l)) =
                            sig_rm.as_object().borrow().get("__l").cloned()
                        {
                            let mut b = l.borrow_mut();
                            b.elements.retain(|h| !values_match(h, &cb));
                        }
                    }
                    Ok(Value::Undefined)
                })))),
            );
            let sig_tif = sig.clone();
            sig.as_object().borrow_mut().set(
                "throwIfAborted",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                    let b = sig_tif.as_object().borrow();
                    if matches!(b.get("aborted"), Some(Value::Bool(true))) {
                        let reason = b.get("reason").cloned().unwrap_or(Value::Undefined);
                        drop(b);
                        return Err(swiftforge_js::Error::new(reason.to_string()));
                    }
                    Ok(Value::Undefined)
                })))),
            );
            sig
        };
        let abort_ctor = Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
            let sig = make_signal();
            let ctrl = Value::object();
            ctrl.as_object().borrow_mut().set("signal", sig.clone());
            ctrl.as_object().borrow_mut().set(
                "abort",
                Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
                    // Already aborted? no-op.
                    let already = matches!(
                        sig.as_object().borrow().get("aborted"),
                        Some(Value::Bool(true))
                    );
                    if already {
                        return Ok(Value::Undefined);
                    }
                    let reason = args.first().cloned().unwrap_or_else(|| {
                        Value::string("AbortError: signal is aborted without reason")
                    });
                    {
                        let mut b = sig.as_object().borrow_mut();
                        b.set("aborted", Value::Bool(true));
                        b.set("reason", reason.clone());
                    }
                    // Build a minimal abort event and dispatch to listeners + onabort.
                    let ev = Value::object();
                    ev.as_object()
                        .borrow_mut()
                        .set("type", Value::string("abort"));
                    ev.as_object().borrow_mut().set("target", sig.clone());
                    let listeners = match sig.as_object().borrow().get("__l").cloned() {
                        Some(Value::Object(l)) => l.borrow().elements.clone(),
                        _ => vec![],
                    };
                    for cb in listeners {
                        let _ = it.invoke(sig.clone(), cb, vec![ev.clone()]);
                    }
                    if let Some(Value::Function(onabort)) =
                        sig.as_object().borrow().get("onabort").cloned()
                    {
                        let _ = it.invoke(sig.clone(), Value::Function(onabort), vec![ev.clone()]);
                    }
                    Ok(Value::Undefined)
                })))),
            );
            Ok(ctrl)
        }))));
        global
            .borrow_mut()
            .define("AbortController".to_string(), abort_ctor);

        // navigator
        let navigator = Value::object();
        navigator
            .as_object()
            .borrow_mut()
            .set(
                "userAgent",
                // The UA a browser-like engine presents. Libraries parse it to
                // decide which features exist (core-js, for one, reads the
                // Chrome version before trusting the native Promise); a made-up
                // name makes every such check take the oldest path.
                Value::string(
                    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
                     AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
                ),
            );
        navigator
            .as_object()
            .borrow_mut()
            .set("appVersion", Value::string("4.0"));
        navigator
            .as_object()
            .borrow_mut()
            .set("language", Value::string("en-US"));
        navigator.as_object().borrow_mut().set(
            "languages",
            Value::array(vec![Value::string("en-US"), Value::string("en")]),
        );
        navigator
            .as_object()
            .borrow_mut()
            .set("platform", Value::string("macOS"));
        navigator
            .as_object()
            .borrow_mut()
            .set("vendor", Value::string(""));
        navigator
            .as_object()
            .borrow_mut()
            .set("hardwareConcurrency", Value::Number(1.0));
        navigator
            .as_object()
            .borrow_mut()
            .set("maxTouchPoints", Value::Number(0.0));
        navigator
            .as_object()
            .borrow_mut()
            .set("onLine", Value::Bool(true));
        navigator
            .as_object()
            .borrow_mut()
            .set("clipboard", Value::object());
        navigator.as_object().borrow_mut().set(
            "sendBeacon",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Bool(true)),
            )))),
        );
        navigator
            .as_object()
            .borrow_mut()
            .set("userAgentData", Value::object());
        // Geolocation, `navigator.clipboard`, `navigator.permissions` and
        // `Notification` attach to this same navigator. Each one asks the host
        // through `permissions.rs`; none of them reaches a device itself.
        crate::permissions::install(interp, &self.state, &navigator);
        // Storage and background work: the global `caches` (also a `window`
        // property) and `navigator.serviceWorker` / `navigator.storage`, all
        // bound to the origin crate's back ends.
        let caches = crate::cache_storage::install(&window, &self.state);
        global.borrow_mut().define("caches".to_string(), caches);
        crate::service_worker::install(interp, &self.state, &navigator);
        crate::opfs::install(&navigator, &self.state);
        global
            .borrow_mut()
            .define("navigator".to_string(), navigator);

        // DOMParser
        let dstate = self.state.clone();
        global.borrow_mut().define(
            "DOMParser".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                let parser = Value::object();
                let st = dstate.clone();
                parser.as_object().borrow_mut().set(
                    "parseFromString",
                    Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                        let html = args.first().map(|v| v.to_string()).unwrap_or_default();
                        let doc = Rc::new(RefCell::new(swiftforge_html::parse(&html)));
                        // register in shared registry under a fresh docKey
                        let key = {
                            let mut docs = st.documents.borrow_mut();
                            docs.push(doc.clone());
                            docs.len() - 1
                        };
                        doc.borrow_mut().set_doc_key(key);
                        let root = doc.borrow().root();
                        let dv = wrap_node_keyed(&doc, key, root);
                        dv.as_object()
                            .borrow_mut()
                            .set("readyState", Value::string("complete"));
                        dv.as_object()
                            .borrow_mut()
                            .set("__isDomParserDoc", Value::Bool(true));
                        if let Some(b) = find_tag(&doc.borrow(), "body") {
                            dv.as_object()
                                .borrow_mut()
                                .set("body", wrap_node_keyed(&doc, key, b));
                        }
                        Ok(dv)
                    })))),
                );
                Ok(parser)
            })))),
        );

        // XMLHttpRequest (minimal, synchronous stub: completes with status 200
        // and an empty body; enough for feature detection and app init).
        global.borrow_mut().define(
            "XMLHttpRequest".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                let xhr = Value::object();
                {
                    let o = xhr.as_object();
                    let mut o = o.borrow_mut();
                    o.set("readyState", Value::Number(0.0));
                    o.set("status", Value::Number(0.0));
                    o.set("statusText", Value::string(""));
                    o.set("responseText", Value::string(""));
                    o.set("response", Value::string(""));
                    o.set("responseType", Value::string(""));
                    o.set("responseURL", Value::string(""));
                    o.set("timeout", Value::Number(0.0));
                    o.set("withCredentials", Value::Bool(false));
                    o.set("onreadystatechange", Value::Null);
                    o.set("onload", Value::Null);
                    o.set("onerror", Value::Null);
                    o.set("onloadend", Value::Null);
                    o.set("__h", Value::array(Vec::new()));
                }
                let set_state = |xhr: &Value, st: f64| {
                    if let Value::Object(o) = xhr {
                        o.borrow_mut().set("readyState", Value::Number(st));
                    }
                };
                xhr.as_object().borrow_mut().set(
                    "open",
                    Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, this, args| {
                            if let Value::Object(o) = &this {
                                let mut o = o.borrow_mut();
                                o.set(
                                    "__method",
                                    args.first().cloned().unwrap_or(Value::string("GET")),
                                );
                                o.set("__url", args.get(1).cloned().unwrap_or(Value::string("")));
                                o.set("readyState", Value::Number(1.0));
                            }
                            Ok(Value::Undefined)
                        },
                    )))),
                );
                xhr.as_object().borrow_mut().set(
                    "setRequestHeader",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::Undefined)
                    })))),
                );
                xhr.as_object().borrow_mut().set(
                    "overrideMimeType",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::Undefined)
                    })))),
                );
                xhr.as_object().borrow_mut().set(
                    "getResponseHeader",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::Null)
                    })))),
                );
                xhr.as_object().borrow_mut().set(
                    "getAllResponseHeaders",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::string(""))
                    })))),
                );
                xhr.as_object().borrow_mut().set(
                    "abort",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::Undefined)
                    })))),
                );
                xhr.as_object().borrow_mut().set(
                    "addEventListener",
                    Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, this, args| {
                            if let Value::Object(o) = &this {
                                let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                                let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                                let arr = o
                                    .borrow()
                                    .get("__h")
                                    .cloned()
                                    .unwrap_or_else(|| Value::array(Vec::new()));
                                if let Value::Object(a) = &arr {
                                    a.borrow_mut()
                                        .elements
                                        .push(Value::array(vec![Value::string(ty), cb]));
                                }
                                o.borrow_mut().set("__h", arr);
                            }
                            Ok(Value::Undefined)
                        },
                    )))),
                );
                xhr.as_object().borrow_mut().set(
                    "removeEventListener",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::Undefined)
                    })))),
                );
                xhr.as_object().borrow_mut().set(
                    "send",
                    Value::Function(Rc::new(Function::Native(Box::new(
                        move |it, this, _args| {
                            let fire = |it: &mut swiftforge_js::Interpreter,
                                        ty: &str|
                             -> swiftforge_js::Result<()> {
                                let ev = Value::object();
                                if let Value::Object(o) = &ev {
                                    o.borrow_mut().set("type", Value::string(ty));
                                }
                                let handlers = if let Value::Object(o) = &this {
                                    o.borrow()
                                        .get("__h")
                                        .cloned()
                                        .unwrap_or_else(|| Value::array(Vec::new()))
                                } else {
                                    Value::array(Vec::new())
                                };
                                if let Value::Object(a) = &handlers {
                                    for h in a.borrow().elements.clone() {
                                        if let Value::Object(p) = &h {
                                            let (hty, cb) = {
                                                let b = p.borrow();
                                                (
                                                    b.elements
                                                        .first()
                                                        .map(|v| v.to_string())
                                                        .unwrap_or_default(),
                                                    b.elements
                                                        .get(1)
                                                        .cloned()
                                                        .unwrap_or(Value::Undefined),
                                                )
                                            };
                                            if hty == ty {
                                                let _ =
                                                    it.invoke(this.clone(), cb, vec![ev.clone()]);
                                            }
                                        }
                                    }
                                }
                                let onprop = format!("on{ty}");
                                if let Value::Object(o) = &this {
                                    if let Some(cb) = o.borrow().get(&onprop).cloned() {
                                        if !matches!(cb, Value::Null | Value::Undefined) {
                                            let _ = it.invoke(this.clone(), cb, vec![ev.clone()]);
                                        }
                                    }
                                }
                                Ok(())
                            };
                            set_state(&this, 2.0);
                            fire(it, "readystatechange")?;
                            set_state(&this, 3.0);
                            fire(it, "readystatechange")?;
                            set_state(&this, 4.0);
                            if let Value::Object(o) = &this {
                                let mut ob = o.borrow_mut();
                                ob.set("status", Value::Number(200.0));
                                ob.set("statusText", Value::string("OK"));
                                ob.set("responseText", Value::string(""));
                                ob.set("response", Value::string(""));
                            }
                            fire(it, "readystatechange")?;
                            fire(it, "load")?;
                            fire(it, "loadend")?;
                            Ok(Value::Undefined)
                        },
                    )))),
                );
                Ok(xhr)
            })))),
        );

        // Event constructors as globals are native `event_ctor`; also `document.createEvent`.
        // requestAnimationFrame / cancelAnimationFrame (controllable clock).
        let state = self.state.clone();
        global.borrow_mut().define(
            "requestAnimationFrame".to_string(),
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |_i, _t, args| {
                    let cb = args.first().cloned().unwrap_or(Value::Undefined);
                    let id = state.timers.borrow_mut().schedule_raf(cb);
                    Ok(Value::Number(id as f64))
                },
            )))),
        );
        let state = self.state.clone();
        global.borrow_mut().define(
            "cancelAnimationFrame".to_string(),
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |_i, _t, args| {
                    let id = args.first().map(|v| v.to_number()).unwrap_or(0.0) as u64;
                    state.timers.borrow_mut().cancel_raf(id);
                    Ok(Value::Undefined)
                },
            )))),
        );
        // performance.now() + mark/measure
        let state = self.state.clone();
        let state_now = state.clone();
        let perf = Value::object();
        perf.as_object().borrow_mut().set(
            "now",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |_i, _t, _a| {
                    Ok(Value::Number(
                        state_now.perf_start.elapsed().as_secs_f64() * 1000.0,
                    ))
                },
            )))),
        );
        perf.as_object().borrow_mut().set(
            "mark",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined),
            )))),
        );
        perf.as_object().borrow_mut().set(
            "measure",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined),
            )))),
        );
        perf.as_object().borrow_mut().set(
            "clearMarks",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined),
            )))),
        );
        perf.as_object().borrow_mut().set(
            "clearMeasures",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined),
            )))),
        );
        perf.as_object().borrow_mut().set(
            "getEntries",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::array(Vec::new())),
            )))),
        );
        perf.as_object().borrow_mut().set(
            "getEntriesByType",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::array(Vec::new())),
            )))),
        );
        perf.as_object().borrow_mut().set(
            "getEntriesByName",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::array(Vec::new())),
            )))),
        );
        perf.as_object().borrow_mut().set(
            "timeOrigin",
            Value::Number(state.perf_start.elapsed().as_secs_f64() * 1000.0),
        );
        global.borrow_mut().define("performance".to_string(), perf);

        // window.getComputedStyle: the host's painted box is the geometry.
        let state = self.state.clone();
        global.borrow_mut().define(
            "getComputedStyle".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let element = args.first().cloned().unwrap_or(Value::Undefined);
                Ok(crate::dom::computed_style(&state, &element))
            })))),
        );

        // Common browser globals used by framework bundles.
        global
            .borrow_mut()
            .define("self".to_string(), window.clone());
        global
            .borrow_mut()
            .define("top".to_string(), window.clone());
        global
            .borrow_mut()
            .define("parent".to_string(), window.clone());

        for (storage_name, kind) in [
            ("localStorage", StorageKind::Local),
            ("sessionStorage", StorageKind::Session),
        ] {
            let s = make_storage(self.state.clone(), kind);
            window.as_object().borrow_mut().set(storage_name, s.clone());
            global.borrow_mut().define(storage_name.to_string(), s);
        }
        let media_state = self.state.clone();
        let match_media = Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let query = args.first().map(|v| v.to_string()).unwrap_or_default();
            let matches = media_query_matches(&media_state, &query);
            let mql = Value::object();
            if let Value::Object(o) = &mql {
                let mut m = o.borrow_mut();
                m.set("matches", Value::Bool(matches));
                m.set("media", Value::string(query));
                m.set("onchange", Value::Null);
                let noop = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                    Ok(Value::Undefined)
                }))));
                m.set("addEventListener", noop.clone());
                m.set("removeEventListener", noop.clone());
                m.set("addListener", noop.clone());
                m.set("removeListener", noop);
                m.set(
                    "dispatchEvent",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::Bool(true))
                    })))),
                );
            }
            Ok(mql)
        }))));
        window
            .as_object()
            .borrow_mut()
            .set("matchMedia", match_media.clone());
        global
            .borrow_mut()
            .define("matchMedia".to_string(), match_media);
        let noop_scroll = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            Ok(Value::Undefined)
        }))));
        for scroll_fn in ["scrollTo", "scrollBy", "scroll"] {
            window
                .as_object()
                .borrow_mut()
                .set(scroll_fn, noop_scroll.clone());
            global
                .borrow_mut()
                .define(scroll_fn.to_string(), noop_scroll.clone());
        }
        for scroll_prop in ["scrollX", "scrollY", "pageXOffset", "pageYOffset"] {
            window
                .as_object()
                .borrow_mut()
                .set(scroll_prop, Value::Number(0.0));
        }
        // WeakMap and WeakSet are real collections from the JS crate
        // (`runtime/builtins/sets.rs`), installed with the other builtins.
        let sheet = Value::object();
        if let Value::Object(o) = &sheet {
            o.borrow_mut().set(
                "replaceSync",
                Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                    Ok(Value::Undefined)
                })))),
            );
            o.borrow_mut().set(
                "insertRule",
                Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                    Ok(Value::Number(0.0))
                })))),
            );
        }
        global.borrow_mut().define(
            "CSSStyleSheet".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                Ok(sheet.clone())
            })))),
        );
        let cer = Value::object();
        let st_ce = self.state.clone();
        if let Value::Object(o) = &cer {
            o.borrow_mut().set(
                "define",
                Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, a| {
                    let name = a.first().map(|v| v.to_string()).unwrap_or_default();
                    let ctor = a.get(1).cloned().unwrap_or(Value::Undefined);
                    it.mark_custom_element(&ctor, &name);
                    st_ce.custom_elements.borrow_mut().insert(name, ctor);
                    Ok(Value::Undefined)
                })))),
            );
            o.borrow_mut().set(
                "get",
                Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                    Ok(Value::Undefined)
                })))),
            );
        }
        global
            .borrow_mut()
            .define("customElements".to_string(), cer);
        for name in [
            "HTMLElement",
            "HTMLUnknownElement",
            "ShadowRoot",
            "DocumentFragment",
            "HTMLTemplateElement",
            "CSSStyleDeclaration",
            "SVGElement",
            "Document",
            "HTMLDivElement",
            "HTMLInputElement",
            "HTMLAnchorElement",
            "HTMLButtonElement",
            "HTMLUListElement",
            "HTMLLIElement",
            "HTMLSpanElement",
            "HTMLStyleElement",
        ] {
            global
                .borrow_mut()
                .define(name.to_string(), event_ctor(name));
        }

        // setTimeout / setInterval / clearTimeout / clearInterval / queueMicrotask
        let state = self.state.clone();
        global.borrow_mut().define(
            "setTimeout".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                let delay = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
                let id = state.timers.borrow_mut().schedule(delay, None, cb);
                Ok(Value::Number(id as f64))
            })))),
        );
        let state = self.state.clone();
        global.borrow_mut().define(
            "setInterval".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                let delay = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
                let id = state
                    .timers
                    .borrow_mut()
                    .schedule(delay, Some(delay.max(1.0)), cb);
                Ok(Value::Number(id as f64))
            })))),
        );
        let state = self.state.clone();
        global.borrow_mut().define(
            "clearTimeout".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let id = args.first().map(|v| v.to_number()).unwrap_or(0.0) as u64;
                state.timers.borrow_mut().clear(id);
                Ok(Value::Undefined)
            })))),
        );
        let clear_timeout = global
            .borrow()
            .get("clearTimeout")
            .clone()
            .unwrap_or(Value::Undefined);
        global
            .borrow_mut()
            .define("clearInterval".to_string(), clear_timeout);
        // queueMicrotask: schedule a 0 timer.
        let state = self.state.clone();
        global.borrow_mut().define(
            "queueMicrotask".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                state.timers.borrow_mut().schedule(0.0, None, cb);
                Ok(Value::Undefined)
            })))),
        );
        global.borrow_mut().define(
            "alert".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                Ok(Value::Undefined)
            })))),
        );
        global.borrow_mut().define(
            "structuredClone".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                Ok(a.first().cloned().unwrap_or(Value::Undefined))
            })))),
        );
        // Proxy comes from the JS crate
        // (`runtime/builtins/proxy.rs::install_proxy`), with real traps;
        // defining a passthrough here would shadow it.
        // Reflect is installed by the JS crate
        // (`runtime/builtins/object.rs::install_reflect`); defining a bare
        // object here would shadow the real one.

        // jQuery: minimal stub so jQuery/Backbone bundles load. Full jQuery is
        // not implemented; this provides a callable `jQuery`/`$` that returns a
        // chainable object and runs `$(fn)` ready-callbacks synchronously.
        let chain_fn: Value =
            Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| Ok(this)))));
        let jq_proto = Value::object();
        let jq_methods = [
            "each",
            "ready",
            "on",
            "off",
            "one",
            "trigger",
            "bind",
            "unbind",
            "delegate",
            "undelegate",
            "live",
            "die",
            "hover",
            "toggle",
            "click",
            "focus",
            "blur",
            "change",
            "submit",
            "keydown",
            "keyup",
            "keypress",
            "mousedown",
            "mouseup",
            "mousemove",
            "mouseenter",
            "mouseleave",
            "mouseover",
            "mouseout",
            "load",
            "unload",
            "resize",
            "scroll",
            "error",
            "ajax",
            "get",
            "post",
            "getJSON",
            "getScript",
            "when",
            "deferred",
            "Callbacks",
            "extend",
            "noConflict",
            "holdReady",
            "release",
            "contains",
            "unique",
            "merge",
            "grep",
            "map",
            "inArray",
            "isArray",
            "isFunction",
            "isEmptyObject",
            "isPlainObject",
            "type",
            "now",
            "trim",
            "param",
            "parseJSON",
            "parseXML",
            "parseHTML",
            "makeArray",
            "globalEval",
            "css",
            "attr",
            "prop",
            "val",
            "text",
            "html",
            "find",
            "children",
            "parent",
            "append",
            "prepend",
            "remove",
            "empty",
            "show",
            "hide",
            "fadeIn",
            "fadeOut",
            "slideDown",
            "slideUp",
            "animate",
            "addClass",
            "removeClass",
            "toggleClass",
            "hasClass",
            "eq",
            "first",
            "last",
            "next",
            "prev",
            "siblings",
            "closest",
            "filter",
            "not",
            "is",
            "has",
            "slice",
            "toArray",
            "get",
            "pushStack",
            "end",
            "add",
            "addBack",
            "contents",
            "wrap",
            "wrapAll",
            "wrapInner",
            "unwrap",
            "replaceWith",
            "replaceAll",
            "detach",
            "before",
            "after",
            "insertBefore",
            "insertAfter",
            "appendTo",
            "prependTo",
            "clone",
            "removeAttr",
            "removeProp",
            "width",
            "height",
            "innerWidth",
            "innerHeight",
            "outerWidth",
            "outerHeight",
            "offset",
            "position",
            "scrollTop",
            "scrollLeft",
            "offsetParent",
            "parents",
            "parentsUntil",
            "nextAll",
            "prevAll",
            "nextUntil",
            "prevUntil",
            "contents",
            "index",
            "size",
            "length",
        ];
        let o = jq_proto.as_object();
        let mut b = o.borrow_mut();
        for m in jq_methods.iter() {
            b.set(*m, chain_fn.clone());
        }
        b.set("fn", jq_proto.clone());
        b.set("prototype", jq_proto.clone());
        b.set("jquery", Value::string("3.6.0"));
        drop(b);
        let jq_proto_c = jq_proto.clone();
        let jquery_fn = Value::Function(Rc::new(Function::Native(Box::new(move |i, _t, args| {
            if let Some(Value::Function(f)) = args.first() {
                let _ = i.invoke(Value::Undefined, Value::Function(f.clone()), Vec::new());
            }
            Ok(jq_proto_c.clone())
        }))));
        // Bundles feature-detect through the *function*: `jQuery.fn.jquery`,
        // `jQuery.extend`, `jQuery.ajax`. Function statics live in the
        // interpreter's function-property table, so mirror them there rather
        // than on the collection object only.
        for m in jq_methods.iter() {
            let _ = interp.set_function_property(&jquery_fn, m, chain_fn.clone());
        }
        let _ = interp.set_function_property(&jquery_fn, "fn", jq_proto.clone());
        let _ = interp.set_function_property(&jquery_fn, "prototype", jq_proto.clone());
        let _ = interp.set_function_property(&jquery_fn, "jquery", Value::string("3.6.0"));
        global
            .borrow_mut()
            .define("jQuery".to_string(), jquery_fn.clone());
        global
            .borrow_mut()
            .define("$".to_string(), jquery_fn.clone());
        let window_val = global.borrow().get("window");
        if let Some(Value::Object(wo)) = window_val {
            let mut wb = wo.borrow_mut();
            wb.set("jQuery", jquery_fn.clone());
            wb.set("$", jquery_fn.clone());
        }
    }

    /// Register one listener on a node, with the options `addEventListener`
    /// was given (`capture`, `once`, `passive`).
    pub(crate) fn add_handler(
        &self,
        doc_key: usize,
        node: NodeId,
        event_type: String,
        cb: Value,
        options: ListenerOptions,
    ) {
        self.state.handlers.borrow_mut().push(crate::event::Listener {
            id: crate::event::next_listener_id(),
            doc_key,
            node,
            event_type,
            callback: cb,
            capture: options.capture,
            once: options.once,
            passive: options.passive,
        });
    }
}

/// Whether a `fetch` response may be read: same-origin always, cross-origin only
/// when the response carries `Access-Control-Allow-Origin` matching the
/// document's origin (or `*`).
///
/// Deliberate subset (ADR 0010, phase 5): there is no `mode`/`credentials`
/// distinction yet (the engine always includes cookies, partitioned per site),
/// so `*` is accepted as well as an exact echo. A non-simple cross-origin
/// request is preflighted first (see `preflight_refusal`).
fn cors_allows(
    doc_origin: Option<&swiftforge_origin::Origin>,
    target: &str,
    headers: &[(String, String)],
) -> bool {
    // A document with no comparable origin (mirror, file) reads anything, as
    // before.
    let Some(doc) = doc_origin else {
        return true;
    };
    // A document with an opaque origin (a `file://` fixture, a mirror) can only
    // ask for an unreadable answer anyway; it is not policed, as before.
    if doc.is_opaque() {
        return true;
    }
    let Ok(target) = swiftforge_origin::Origin::parse(target) else {
        return true;
    };
    if doc.is_same_origin(&target) {
        return true;
    }
    // The last header wins, as in a browser.
    headers
        .iter()
        .rev()
        .find(|(name, _)| name.eq_ignore_ascii_case("access-control-allow-origin"))
        .map(|(_, value)| {
            let value = value.trim();
            value == "*" || value.eq_ignore_ascii_case(&doc.serialize())
        })
        .unwrap_or(false)
}

/// The method and body `fetch(url, init)` asks for. A method the engine does not
/// know falls back to `GET` (never to something the page did not ask for), and
/// page script cannot set request headers at all.
fn fetch_init(
    init: Option<&Value>,
) -> (
    swiftforge_net::Method,
    Option<Vec<u8>>,
    Vec<(String, String)>,
) {
    let Some(Value::Object(obj)) = init else {
        return (swiftforge_net::Method::Get, None, Vec::new());
    };
    let b = obj.borrow();
    let method = b
        .get("method")
        .map(|v| v.to_string())
        .and_then(|name| swiftforge_net::Method::parse(&name))
        .unwrap_or(swiftforge_net::Method::Get);
    let body = match b.get("body") {
        None | Some(Value::Undefined) | Some(Value::Null) => None,
        Some(value) => Some(value.to_string().into_bytes()),
    };
    (method, body, script_headers(&b))
}

/// The headers the page asked for, minus the ones that are the engine's to set.
/// A forbidden name is dropped rather than honoured: the page cannot become the
/// source of `Origin`, `Cookie` or `Host`.
fn script_headers(init: &swiftforge_js::Object) -> Vec<(String, String)> {
    let Some(Value::Object(headers)) = init.get("headers") else {
        return Vec::new();
    };
    headers
        .borrow()
        .ordered()
        .into_iter()
        .filter(|(name, _)| !is_forbidden_header(name))
        .filter_map(|(name, value)| match value {
            Value::Undefined | Value::Null => None,
            other => Some((name, other.to_string())),
        })
        .collect()
}

/// A header the page may never set: the engine's identity and transport ones.
fn is_forbidden_header(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if name.starts_with("proxy-") || name.starts_with("sec-") {
        return true;
    }
    matches!(
        name.as_str(),
        "accept-charset"
            | "accept-encoding"
            | "access-control-request-headers"
            | "access-control-request-method"
            | "connection"
            | "content-length"
            | "cookie"
            | "cookie2"
            | "date"
            | "host"
            | "keep-alive"
            | "origin"
            | "referer"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "via"
    )
}

/// A CORS-safelisted request header: setting one never triggers a preflight.
fn is_safelisted_header(name: &str, value: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if matches!(
        name.as_str(),
        "accept" | "accept-language" | "content-language"
    ) {
        return true;
    }
    if name != "content-type" {
        return false;
    }
    let essence = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    matches!(
        essence.as_str(),
        "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"
    )
}

/// The lowercase names of the page's headers that a preflight must ask for, in a
/// stable order (sorted, deduplicated).
fn unsafe_request_headers(headers: &[(String, String)]) -> Vec<String> {
    let mut names: Vec<String> = headers
        .iter()
        .filter(|(name, value)| !is_safelisted_header(name, value))
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Whether `target` is another origin than the document's. A document with no
/// comparable origin (mirror, file) is never cross-origin here: its fetches are
/// already unpoliced, as before.
fn is_cross_origin(doc: Option<&swiftforge_origin::Origin>, target: &str) -> bool {
    let Some(doc) = doc else { return false };
    if doc.is_opaque() {
        return false;
    }
    match swiftforge_origin::Origin::parse(target) {
        Ok(target) => !doc.is_same_origin(&target),
        Err(_) => false,
    }
}

/// Why a preflight answer does not allow `method`, if it does not.
fn preflight_refusal(
    resp: &swiftforge_net::Response,
    doc: Option<&swiftforge_origin::Origin>,
    method: &swiftforge_net::Method,
    requested_headers: &[String],
) -> Option<String> {
    if !(200..300).contains(&resp.status) {
        return Some(format!("status {}", resp.status));
    }
    if !cors_allows(doc, &resp.url, &resp.headers) {
        return Some("no matching Access-Control-Allow-Origin".to_string());
    }
    if !requested_headers.is_empty() {
        let allowed = resp
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("access-control-allow-headers"))
            .map(|(_, value)| value.clone());
        if let Some(missing) = match allowed {
            Some(list) => {
                let list: Vec<String> = list
                    .split(',')
                    .map(|entry| entry.trim().to_ascii_lowercase())
                    .collect();
                if list.iter().any(|entry| entry == "*") {
                    None
                } else {
                    requested_headers
                        .iter()
                        .find(|name| !list.contains(name))
                        .cloned()
                }
            }
            None => requested_headers.first().cloned(),
        } {
            return Some(format!(
                "Access-Control-Allow-Headers does not allow {missing}"
            ));
        }
    }
    // A simple method needs no entry: the page may only make it safer (`GET`,
    // `HEAD`, `POST` with a form/plain body) by adding a header.
    if method.is_simple() {
        return None;
    }
    let methods = resp
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("access-control-allow-methods"))
        .map(|(_, value)| value.clone());
    match methods {
        Some(value)
            if value.split(',').any(|allowed| {
                let allowed = allowed.trim();
                allowed == "*" || allowed.eq_ignore_ascii_case(method.as_str())
            }) =>
        {
            None
        }
        Some(_) => Some(format!(
            "Access-Control-Allow-Methods does not allow {}",
            method.as_str()
        )),
        None => Some("no Access-Control-Allow-Methods".to_string()),
    }
}

/// `history.pushState(state, title, url)` / `replaceState`: move the document
/// URL without a load, remember the state object, and keep `history` honest.
///
/// Same-origin only: the new URL must resolve to the document's own origin, and
/// `replaceState` rewrites the current entry instead of adding one.
fn push_state(
    state: &Rc<WebState>,
    history: &Value,
    args: &[Value],
    replace: bool,
) -> Result<Value, swiftforge_js::Error> {
    let current = state.page_url.borrow().clone();
    let candidate = args
        .get(2)
        .map(|value| value.to_string())
        .unwrap_or_default();
    if !candidate.is_empty()
        && candidate != "undefined"
        && candidate != "null"
        && !current.is_empty()
    {
        let resolved = resolve_against(&current, &candidate);
        let same_origin = (resolved.starts_with("http://") || resolved.starts_with("https://"))
            && swiftforge_origin::Origin::from_page_url(&resolved)
                == swiftforge_origin::Origin::from_page_url(&current);
        if !same_origin {
            return Err(swiftforge_js::Error::new(format!(
                "SecurityError: history cannot move to another origin ({resolved})"
            )));
        }
        set_document_url(state, &resolved);
    }
    *state.history_state.borrow_mut() = args.first().cloned().unwrap_or(Value::Undefined);
    if !replace {
        state.history_len.set(state.history_len.get() + 1);
    }
    if let Value::Object(entry) = history {
        let mut entry = entry.borrow_mut();
        entry.set("length", Value::Number(state.history_len.get() as f64));
        entry.set("state", state.history_state.borrow().clone());
    }
    Ok(Value::Undefined)
}
