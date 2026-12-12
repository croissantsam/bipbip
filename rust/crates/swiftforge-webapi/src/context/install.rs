use super::*;

// The globals are installed area by area, so no file outgrows the size
// limit (`AGENTS.md` rule 6). `install_globals` calls each in order.
mod abort;
mod console;
mod custom_elements_api;
mod dom;
mod dom_parser;
mod fetch;
pub(crate) mod fetch_policy;
mod history_api;
mod isolation;
mod jquery;
mod navigator;
mod performance_api;
mod range;
mod storage_api;
mod timers_api;
mod window_api;
mod window_events;
mod xhr;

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

    /// Lend the page live bodies for `EventSource`: a URL in, a reader out.
    ///
    /// The host decides where the bytes come from — the transport itself in
    /// process, the browser's chunks in a renderer (ADR 0010) — so this crate
    /// never opens a connection for a page.
    pub fn set_stream_opener(
        &self,
        opener: Rc<dyn Fn(&str) -> Option<Box<dyn std::io::Read + Send>>>,
    ) {
        *self.state.stream_opener.borrow_mut() = Some(opener);
    }

    /// Install a transport that page `fetch` may run on a worker, so the
    /// interpreter keeps running while the network answers (ADR 0056, step 2).
    ///
    /// The transport must be `Send + Sync`: several fetches can be in flight
    /// at once, and none of them runs on this thread. A host that leaves this
    /// unset keeps the blocking call, which is right for a fetcher that reads
    /// a pipe inline (the renderer) or a test's `Rc` mock.
    pub fn set_fetch_dispatch(&self, dispatch: crate::fetch_async::Dispatch) {
        *self.state.fetch_dispatch.borrow_mut() = Some(dispatch);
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
            fetch_dispatch: RefCell::new(None),
            pending_fetches: RefCell::new(std::collections::HashMap::new()),
            next_fetch_id: std::cell::Cell::new(1),
            fetch_done: crate::fetch_async::done_queue(),
            fetch_signal: std::sync::Arc::new(crate::fetch_async::FetchSignal::default()),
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
            permissions: RefCell::new(swiftforge_device::Permissions::default()),
            audio_output: RefCell::new(None),
            display_capture: RefCell::new(None),
            sockets: RefCell::new(Vec::new()),
            event_sources: RefCell::new(Vec::new()),
            stream_opener: RefCell::new(None),
            fullscreen: RefCell::new(None),
            workers: RefCell::new(Vec::new()),
            service_workers: RefCell::new(None),
            service_worker_target: RefCell::new(None),
        });
        // A new page starts with nothing focused: focus is per thread, so a
        // previous page's element must not answer `document.activeElement`.
        crate::dom::focus::clear();
        // …and no modal dialog from the previous page may answer for this one's.
        crate::dom::dialog::clear();
        // …nor an open popover.
        crate::dom::popover::clear();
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

    /// Install the Web Audio graph and tell the media crate which page answers
    /// for its elements.
    ///
    /// Web Audio reads the document clock only (ADR 0051). `<video>`/`<audio>`
    /// read this document's clock, fetcher and event dispatch, so the media
    /// crate is told which page answers for them.
    fn install_audio_and_media(&self, global: &swiftforge_js::runtime::Env) {
        // Web Audio: `AudioContext` and its oscillator/gain/analyser graph, in
        // `swiftforge-webaudio` (ADR 0051). It reads the document clock only.
        let audio_host: Rc<dyn swiftforge_webaudio::Host> = self.state.clone();
        swiftforge_webaudio::install(global, &audio_host);
        let media_host: Rc<dyn swiftforge_media::Host> = self.state.clone();
        swiftforge_media::register(media_host);
    }

    /// Install global bindings into `interp`.
    ///
    /// The areas are installed in the order a page can observe: `window` and
    /// its `location` first, then each surface that hangs off it.
    pub fn install_globals(&self, interp: &mut Interpreter) {
        // `WebAssembly` is a Web API, not a language feature: the JS engine does
        // not install it (ADR 0047), so every interpreter this host runs — the
        // main document and each iframe — gets it here.
        swiftforge_wasm::install(interp);
        let global = interp.global();
        let _document = bind_dom(&self.state.dom, &global);

        self.install_console(interp, &global);
        // IntersectionObserver / ResizeObserver, flushed by the event loop
        // after every pump (geometry from a real style + layout pass).
        crate::observers::install(interp, &self.state.clone());
        self.install_audio_and_media(&global);

        let window = self.install_window();
        self.install_history(&global, &window);
        self.install_window_events(&window);
        self.install_window_timers(&window);
        self.install_range(interp, &global, &window);
        self.install_report_error(&global, &window);
        global
            .borrow_mut()
            .define("globalThis".to_string(), window.clone());
        // `global` is a non-standard alias many bundles expect (Node-style).
        global
            .borrow_mut()
            .define("global".to_string(), window.clone());

        // `Blob`: the bytes a recorder hands the page, and the readers that
        // take them back out.
        crate::blob::install(&global);
        // `MediaRecorder`: the sound of a captured stream, as one `audio/wav`
        // blob. A video recording needs an encoder the engine does not have.
        crate::recorder::install(&global);
        self.install_fetch(interp, &global);
        // document.defaultView -> window
        _document
            .as_object()
            .borrow_mut()
            .set("defaultView", self.window_value());

        self.install_dom_globals(interp, &global);
        // `MediaSource` and the object-URL methods on the runtime's `URL`.
        crate::media_source::install(interp, &global, &self.state.clone());
        // WebCodecs: a page decodes its own chunks through the platform decoder.
        swiftforge_webcodecs::install(&global);
        // `captureStream`'s reader: a page reads a track as WebCodecs frames.
        swiftforge_capture::install(&global);
        self.install_abort(interp, &global);
        self.install_navigator(interp, &global, &window);
        // `WebSocket`: the socket lives in `swiftforge-net`, the binding here.
        self.install_websocket(interp, &global, &window);
        self.install_event_source(interp, &global, &window);
        // `Worker`: a realm of its own, owned by this document.
        self.install_worker(interp, &global, &window);
        self.install_dom_parser(interp, &global);
        self.install_xhr(interp, &global);
        // Event constructors as globals are native `event_ctor`; also `document.createEvent`.
        // requestAnimationFrame / cancelAnimationFrame (controllable clock).
        self.install_raf_globals(&global);
        self.install_performance(&global);
        self.install_computed_style(&global);
        self.install_window_aliases(&global, &window);
        self.install_storage(&global, &window);
        self.install_match_media(&global, &window);
        self.install_scroll_stubs(&global, &window);
        self.install_css_sheet(&global);
        self.install_custom_elements(&global);
        self.install_element_ctors(&global);
        self.install_timers(&global);
        self.install_misc_globals(&global);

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
