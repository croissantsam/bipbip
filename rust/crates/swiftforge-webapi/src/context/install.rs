use super::*;

// The globals are installed area by area, so no file outgrows the 1000-line
// limit (`AGENTS.md` rule 6). `install_globals` calls each in order.
mod abort;
mod console;
mod dom;
mod dom_parser;
mod fetch;
mod fetch_policy;
mod jquery;
mod navigator;
mod range;
mod isolation;
mod xhr;

use fetch_policy::*;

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
            page_id: crate::context::next_page_id(),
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
            cross_origin_isolated: std::cell::Cell::new(false),
            shared_array_buffer: RefCell::new(None),
            selection: RefCell::new(std::collections::HashMap::new()),
            permissions: RefCell::new(crate::permissions::Permissions::default()),
        });
        // A new page starts with nothing focused: focus is per thread, so a
        // previous page's element must not answer `document.activeElement`.
        crate::dom::focus::clear();
        // …and no wrapper from the previous page may answer for this one's
        // nodes, which reuse the same `docKey` 0.
        crate::dom::clear_wrappers();
        // Mutation observers need no reset here: each one records the page that
        // registered it (`Context::page_identity`), and delivery compares that
        // id before it compares a node, so a stale observer never matches. A
        // frame document is built here too, and it must NOT drop its parent's
        // observers; only a top-level page load drops the previous page's
        // (`InteractivePage::new`).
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

    /// Install `indexedDB`, as a global and as a `window` property.
    ///
    /// The binding itself is `swiftforge-indexeddb` (ADR 0048); this method
    /// hands it the host surface it needs and nothing else of `WebState`.
    fn install_indexed_db(&self, global: &swiftforge_js::runtime::Env, window: &Value) {
        let host: Rc<dyn swiftforge_indexeddb::Host> = self.state.clone();
        let factory = swiftforge_indexeddb::factory(&host);
        global
            .borrow_mut()
            .define("indexedDB".to_string(), factory.clone());
        if let Value::Object(o) = window {
            o.borrow_mut().set("indexedDB", factory);
        }
    }

    /// Install global bindings into `interp`.
    pub fn install_globals(&self, interp: &mut Interpreter) {
        // `WebAssembly` is a Web API, not a language feature: the JS engine does
        // not install it (ADR 0047), so every interpreter this host runs — the
        // main document and each iframe — gets it here.
        swiftforge_wasm::install(interp);
        let global = interp.global();
        let _document = bind_dom(&self.state.dom, &global);

        self.install_console(interp, &global);
        let state = self.state.clone();
        // IntersectionObserver / ResizeObserver, flushed by the event loop
        // after every pump (geometry from a real style + layout pass).
        crate::observers::install(interp, &state);

        // Web Audio: `AudioContext` and its oscillator/gain/analyser graph, in
        // `swiftforge-webaudio` (ADR 0051). It reads the document clock only.
        let audio_host: Rc<dyn swiftforge_webaudio::Host> = self.state.clone();
        swiftforge_webaudio::install(&global, &audio_host);
        // `<video>`/`<audio>` read this document's clock, fetcher and event
        // dispatch, so the media crate is told which page answers for them.
        let media_host: Rc<dyn swiftforge_media::Host> = self.state.clone();
        swiftforge_media::register(media_host);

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
        self.install_range(interp, &global, &window);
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

        self.install_fetch(interp, &global);
        let state = self.state.clone();
        // document.defaultView -> window
        _document
            .as_object()
            .borrow_mut()
            .set("defaultView", self.window_value());

        self.install_dom_globals(interp, &global);
        self.install_abort(interp, &global);
        self.install_navigator(interp, &global, &window);
        self.install_dom_parser(interp, &global);
        self.install_xhr(interp, &global);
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

        self.install_jquery(interp, &global);
        // `indexedDB`, the store applications keep their records in.
        self.install_indexed_db(&global, &window);
        // `crossOriginIsolated`, and `SharedArrayBuffer` only when it holds.
        self.install_isolation(interp, &global, &window);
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


// The fetch policy helpers live in `fetch_policy.rs`.
