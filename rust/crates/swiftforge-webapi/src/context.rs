//! The host context bridging JS to DOM, timers, and the console.
//!
//! Per-frame document isolation: a shared `documents` registry keyed by
//! `docKey`; nested iframe documents are real `SharedDom`s; `contentDocument`
//! / `contentWindow` return per-frame nodes/window; `frame.src` is fetched
//! through `Fetcher` and nested scripts execute in the frame context; `onload`
//! fires after nested scripts complete. No benchmark special-casing.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_dom::{Document, NodeId};
use swiftforge_js::{Context, Function, Interpreter, Object, Value};

use crate::dom::{
    bind_dom, build_snapshot, snapshot_node, unwrap_doc_key, unwrap_node, wrap_node_keyed, DocRegistry,
    DOMHandle, DOM_NODE_CLASS, NodeSnapshot,
};
use crate::timers::TimerQueue;

/// Format a value for console output. Strings/numbers/primitives use their
/// normal string form; objects are expanded so framework-reported errors are
/// legible: Error-like objects (`message`/`stack`) print their message and
/// stack, plain objects print their own `key: value` pairs. This is what makes
/// `console.error(err)` from React useful without patching the bundle.
fn console_arg(v: &Value) -> String {
    if let Value::Object(o) = v {
        let b = o.borrow();
        if let Some(m) = b.get("message") {
            let mut s = console_arg(m);
            if let Some(st) = b.get("stack") {
                let st = console_arg(st);
                if !st.is_empty() && st != s {
                    s.push('\n');
                    s.push_str(&st);
                }
            }
            return s;
        }
        if let Some(st) = b.get("stack") {
            let st = console_arg(st);
            if !st.is_empty() {
                return st;
            }
        }
        let keys = b.keys();
        if keys.is_empty() {
            return "{}".to_string();
        }
        let parts: Vec<String> = keys
            .iter()
            .filter_map(|k| b.get(k).map(|val| format!("{k}: {}", console_arg(val))))
            .collect();
        return format!("{{ {} }}", parts.join(", "));
    }
    v.to_string()
}

/// Split an absolute URL into (pathname, search, hash). `search` includes the
/// leading `?` (or is empty); `hash` includes the leading `#` (or is empty).
fn split_url(url: &str) -> (String, String, String) {
    let (before_hash, hash) = match url.find('#') {
        Some(i) => (&url[..i], &url[i..]),
        None => (url, ""),
    };
    let (path_part, search) = match before_hash.find('?') {
        Some(i) => (&before_hash[..i], &before_hash[i..]),
        None => (before_hash, ""),
    };
    // Drop scheme://host, keep the path (default "/").
    let path = match path_part.find("://") {
        Some(i) => {
            let after = &path_part[i + 3..];
            match after.find('/') {
                Some(j) => after[j..].to_string(),
                None => "/".to_string(),
            }
        }
        None => path_part.to_string(),
    };
    (path, search.to_string(), hash.to_string())
}

/// Resolve a possibly-relative URL `spec` against a document `base` URL.
/// Absolute http(s) URLs pass through; root-relative (`/x`) resolves against
/// the origin; path-relative resolves against the base directory. Non-http
/// bases (e.g. file mirrors) leave `spec` unchanged.
fn resolve_against(base: &str, spec: &str) -> String {
    if spec.starts_with("http://") || spec.starts_with("https://") || spec.starts_with("data:") {
        return spec.to_string();
    }
    if !base.starts_with("http://") && !base.starts_with("https://") {
        return spec.to_string();
    }
    if let Some(rest) = spec.strip_prefix('/') {
        // Root-relative: keep scheme://host, drop any base path.
        if let Some(scheme_end) = base.find("://") {
            let after = &base[scheme_end + 3..];
            let host_end = after.find('/').unwrap_or(after.len());
            let origin = &base[..scheme_end + 3 + host_end];
            return format!("{origin}/{rest}");
        }
        return spec.to_string();
    }
    if spec.starts_with('?') || spec.starts_with('#') {
        return format!("{base}{spec}");
    }
    // Path-relative: resolve against the base directory, normalising . / ...
    let dir = match base.rfind('/') {
        Some(i) => &base[..=i],
        None => return spec.to_string(),
    };
    let joined = format!("{dir}{spec}");
    let mut parts: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// Shared, reference-counted web state.
pub struct WebState {
    pub dom: Rc<RefCell<Document>>,
    pub timers: RefCell<TimerQueue>,
    /// Event handlers: (doc_key, NodeId, event_type, callback).
    pub handlers: RefCell<Vec<(usize, NodeId, String, Value)>>,
    /// Registered custom element constructors by tag name.
    pub custom_elements: RefCell<std::collections::HashMap<String, Value>>,
    /// Shadow roots by (docKey, host NodeId).
    pub shadow_roots: RefCell<std::collections::HashMap<(usize, NodeId), Value>>,
    /// Upgraded custom-element instances by (docKey, host NodeId).
    pub custom_instances: RefCell<std::collections::HashMap<(usize, NodeId), Value>>,
    /// Document currently executing scripts (for custom element creation).
    pub active_doc: std::cell::Cell<usize>,
    /// Captured console output.
    pub console: RefCell<Vec<String>>,
    /// Module sources for ES imports: specifier -> source text.
    pub modules: RefCell<std::collections::HashMap<String, String>>,
    /// Optional network fetcher for on-demand module loading (dynamic import).
    pub fetcher: RefCell<Option<Rc<dyn swiftforge_net::Fetcher>>>,
    /// Source maps by module URL (for minified name linking).
    pub sourcemaps: RefCell<std::collections::HashMap<String, crate::sourcemap::SourceMap>>,
    /// window event handlers: (type, callback).
    pub window_handlers: RefCell<Vec<(String, swiftforge_js::Value)>>,
    /// docKey -> document registry (0 = main; >0 nested iframes).
    pub documents: DocRegistry,
    /// Nested iframe frames keyed by (doc_key, iframe NodeId).
    pub frames: RefCell<std::collections::HashMap<(usize, NodeId), Frame>>,
    /// Resource root for loading `iframe.src` through a `Fetcher`.
    pub mirror_root: RefCell<String>,
    /// Absolute URL of the loaded document. Used to resolve relative
    /// `fetch()` / dynamic-import specifiers against the page origin.
    pub page_url: RefCell<String>,
    /// The `window.location` object, kept so `set_page_url` can populate
    /// href/pathname/search/hash once the document URL is known.
    pub location_obj: RefCell<Option<Value>>,
    /// Monotonic origin for `performance.now()` (real elapsed wall-clock ms,
    /// independent of the virtual timer/RAF clock).
    pub perf_start: std::time::Instant,
    /// Event-loop pump watchdog: remaining pumps and exhaustion flag.
    pub pump_budget: std::cell::Cell<u64>,
    pub pump_exhausted: std::cell::Cell<bool>,
    /// Step budget for nested-frame child scripts (watchdog).
    pub child_step_budget: std::cell::Cell<u64>,
    /// Currently executing classic `<script>` element (`document.currentScript`).
    pub current_script: std::cell::Cell<Option<NodeId>>,
    /// Main window value.
    pub window: RefCell<Option<Value>>,
}

/// A nested document frame (iframe).
#[derive(Clone)]
pub struct Frame {
    pub document: Rc<RefCell<Document>>,
    pub window: Value,
    pub doc_key: usize,
    pub src: String,
    /// iframe node (in parent document).
    pub node: NodeId,
    /// parent doc_key.
    pub parent_key: usize,
}

/// The JS host context.
pub struct WebContext {
    pub state: Rc<WebState>,
    dom_handle: DOMHandle,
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
        *self.state.page_url.borrow_mut() = url.clone();
        if let Some(Value::Object(loc)) = self.state.location_obj.borrow().clone() {
            let mut b = loc.borrow_mut();
            b.set("href", Value::string(url.clone()));
            let (path, search, hash) = split_url(&url);
            b.set("pathname", Value::string(path));
            b.set("search", Value::string(search));
            b.set("hash", Value::string(hash));
        }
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

    fn new_with_state(dom: Rc<RefCell<Document>>) -> (WebContext, Value) {
        let documents: DocRegistry = Rc::new(RefCell::new(vec![dom.clone()]));
        let state = Rc::new(WebState {
            dom: dom.clone(),
            timers: RefCell::new(TimerQueue::new()),
            handlers: RefCell::new(Vec::new()),
            custom_elements: RefCell::new(std::collections::HashMap::new()),
            shadow_roots: RefCell::new(std::collections::HashMap::new()),
            custom_instances: RefCell::new(std::collections::HashMap::new()),
            active_doc: std::cell::Cell::new(0),
            console: RefCell::new(Vec::new()),
            modules: RefCell::new(std::collections::HashMap::new()),
            fetcher: RefCell::new(None),
            sourcemaps: RefCell::new(std::collections::HashMap::new()),
            window_handlers: RefCell::new(Vec::new()),
            documents: documents.clone(),
            frames: RefCell::new(std::collections::HashMap::new()),
            mirror_root: RefCell::new(".".to_string()),
            page_url: RefCell::new(String::new()),
            location_obj: RefCell::new(None),
            perf_start: std::time::Instant::now(),
            pump_budget: std::cell::Cell::new(u64::MAX),
            pump_exhausted: std::cell::Cell::new(false),
            child_step_budget: std::cell::Cell::new(2_000_000),
            current_script: std::cell::Cell::new(None),
            window: RefCell::new(None),
        });
        let ctx = WebContext {
            state: state.clone(),
            dom_handle: DOMHandle::with_docs(documents, dom),
        };
        (ctx, Value::Undefined)
    }

    /// Build a context sharing an existing state.
    pub fn from_state(state: Rc<WebState>) -> WebContext {
        WebContext {
            dom_handle: DOMHandle::with_docs(state.documents.clone(), state.dom.clone()),
            state,
        }
    }

    fn dom_handle(&self) -> &DOMHandle { &self.dom_handle }

    /// The main window value.
    pub fn window_value(&self) -> Value {
        self.state.window.borrow().clone().unwrap_or_else(Value::object)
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
                    let prefix = if m == "log" { String::new() } else { format!("[{m}] ") };
                    state.console.borrow_mut().push(format!("{prefix}{}", parts.join(" ")));
                    Ok(Value::Undefined)
                })))),
            );
        }
        global.borrow_mut().define("console".to_string(), console);

        // window
        let window = Value::object();
        window.as_object().borrow_mut().set("__isWindow", Value::Bool(true));
        let win_loc = Value::object();
        win_loc.as_object().borrow_mut().set("hash", Value::string(""));
        win_loc.as_object().borrow_mut().set("href", Value::string(""));
        win_loc.as_object().borrow_mut().set("pathname", Value::string("/"));
        win_loc.as_object().borrow_mut().set("search", Value::string(""));
        *self.state.location_obj.borrow_mut() = Some(win_loc.clone());
        window.as_object().borrow_mut().set("location", win_loc);
        window.as_object().borrow_mut().set("defaultView", window.clone());
        window.as_object().borrow_mut().set("document", _document.clone());
        window.as_object().borrow_mut().set("screenX", Value::Number(0.0));
        window.as_object().borrow_mut().set("screenY", Value::Number(0.0));
        // window.history
        let history = Value::object();
        history.as_object().borrow_mut().set("pushState", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        history.as_object().borrow_mut().set("replaceState", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        history.as_object().borrow_mut().set("back", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        history.as_object().borrow_mut().set("forward", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        history.as_object().borrow_mut().set("go", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        history.as_object().borrow_mut().set("length", Value::Number(1.0));
        window.as_object().borrow_mut().set("history", history);
        // window.addEventListener
        let state = self.state.clone();
        window.as_object().borrow_mut().set(
            "addEventListener",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(move |_i, _t, args| {
                let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                state.window_handlers.borrow_mut().push((ty, cb));
                Ok(Value::Undefined)
            })))),
        );
        window.as_object().borrow_mut().set("removeEventListener", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        // requestAnimationFrame / cancelAnimationFrame on window too.
        let state = self.state.clone();
        window.as_object().borrow_mut().set(
            "requestAnimationFrame",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(move |_i, _t, args| {
                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                let id = state.timers.borrow_mut().schedule_raf(cb);
                Ok(Value::Number(id as f64))
            })))),
        );
        window.as_object().borrow_mut().set("cancelAnimationFrame", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        window.as_object().borrow_mut().set("setTimeout", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        *self.state.window.borrow_mut() = Some(window.clone());
        global.borrow_mut().define("window".to_string(), window.clone());

        // reportError: browsers expose it, and React routes recoverable
        // hydration errors through it. Without it those errors vanish and the
        // only trace left is the generic "error #423" fallback.
        let state = self.state.clone();
        let report_error = Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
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
            state.console.borrow_mut().push(format!("[reportError] {desc}"));
            Ok(Value::Undefined)
        }))));
        global.borrow_mut().define("reportError".to_string(), report_error.clone());
        window.as_object().borrow_mut().set("reportError", report_error);
        global.borrow_mut().define("globalThis".to_string(), window.clone());
        // `global` is a non-standard alias many bundles expect (Node-style).
        global.borrow_mut().define("global".to_string(), window.clone());

        // fetch: minimal synchronous fetch returning a resolved Promise.
        let state = self.state.clone();
        let fetch_fn = Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let url = args.first().map(|v| v.to_string()).unwrap_or_default();
            let state = state.clone();
            // Resolve relative specifiers against the document origin so
            // client-side RPCs (e.g. TanStack Start /_serverFn/...) hit the
            // real server that served the page.
            let resolved = {
                let page = state.page_url.borrow().clone();
                resolve_against(&page, &url)
            };
            if std::env::var("SF_DEBUG_FETCH").is_ok() { eprintln!("FETCH url={:?} resolved={:?}", url, resolved); }
            let (status, text, ok) = if resolved.starts_with("http://") || resolved.starts_with("https://") {
                let fetcher = swiftforge_net::UreqFetcher::new();
                match swiftforge_net::Fetcher::fetch(&fetcher, &resolved, swiftforge_net::RedirectPolicy::default()) {
                    Ok(resp) => {
                        let r = resp.into_resource();
                        (200u16, r.text(), true)
                    }
                    Err(_) => (404u16, String::new(), false),
                }
            } else {
                let root = state.mirror_root.borrow().clone();
                let fetcher = swiftforge_net::FileFetcher::new(&root);
                match swiftforge_net::Fetcher::fetch(&fetcher, &resolved, swiftforge_net::RedirectPolicy::default()) {
                    Ok(resp) => {
                        let r = resp.into_resource();
                        (200u16, r.text(), true)
                    }
                    Err(_) => (404u16, String::new(), false),
                }
            };
            let promise = it.new_promise();
            let resp = Value::object();
            resp.as_object().borrow_mut().set("ok", Value::Bool(ok));
            resp.as_object().borrow_mut().set("status", Value::Number(status as f64));
            resp.as_object().borrow_mut().set("url", Value::string(url.clone()));
            let text_c = text.clone();
            resp.as_object().borrow_mut().set("text", Value::Function(Rc::new(Function::Native(Box::new(move |interp, _t, _a| {
                let p = interp.new_promise();
                interp.resolve_promise(p.clone(), Value::string(text_c.clone()))?;
                Ok(Value::Promise(p))
            })))));
            let text_c = text.clone();
            resp.as_object().borrow_mut().set("json", Value::Function(Rc::new(Function::Native(Box::new(move |interp, _t, _a| {
                let p = interp.new_promise();
                interp.resolve_promise(p.clone(), Value::string(text_c.clone()))?;
                Ok(Value::Promise(p))
            })))));
            it.resolve_promise(promise.clone(), resp)?;
            Ok(Value::Promise(promise))
        }))));
        global.borrow_mut().define("fetch".to_string(), fetch_fn);
        // document.defaultView -> window
        _document.as_object().borrow_mut().set("defaultView", self.window_value());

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
            o.borrow_mut().set("ENTITY_REFERENCE_NODE", Value::Number(5.0));
            o.borrow_mut().set("ENTITY_NODE", Value::Number(6.0));
            o.borrow_mut().set("PROCESSING_INSTRUCTION_NODE", Value::Number(7.0));
            o.borrow_mut().set("COMMENT_NODE", Value::Number(8.0));
            o.borrow_mut().set("DOCUMENT_NODE", Value::Number(9.0));
            o.borrow_mut().set("DOCUMENT_TYPE_NODE", Value::Number(10.0));
            o.borrow_mut().set("DOCUMENT_FRAGMENT_NODE", Value::Number(11.0));
            o.borrow_mut().set("NOTATION_NODE", Value::Number(12.0));
            o.borrow_mut().set("DOCUMENT_POSITION_DISCONNECTED", Value::Number(1.0));
            o.borrow_mut().set("DOCUMENT_POSITION_PRECEDING", Value::Number(2.0));
            o.borrow_mut().set("DOCUMENT_POSITION_FOLLOWING", Value::Number(4.0));
            o.borrow_mut().set("DOCUMENT_POSITION_CONTAINS", Value::Number(8.0));
            o.borrow_mut().set("DOCUMENT_POSITION_CONTAINED_BY", Value::Number(16.0));
            o.borrow_mut().set("DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC", Value::Number(32.0));
        }
        global.borrow_mut().define("Node".to_string(), node_ctor);

        // Element, HTMLElement - return `this` for `super()` calls
        for name in ["Element", "HTMLElement"] {
            let ctor = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined)))));
            global.borrow_mut().define(name.to_string(), ctor);
        }

        for name in ["NodeList", "HTMLCollection", "EventTarget", "Event", "CustomEvent", "KeyboardEvent", "MouseEvent", "WheelEvent", "FocusEvent", "InputEvent"] {
            global.borrow_mut().define(name.to_string(), event_ctor(name));
        }
        global.borrow_mut().define("CustomEvent".to_string(), event_ctor("CustomEvent"));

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
                        sig_add.as_object().borrow().get("__l").unwrap().as_object().borrow_mut().elements.push(cb);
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
                        if let Some(Value::Object(l)) = sig_rm.as_object().borrow().get("__l").cloned() {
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
                    let already = matches!(sig.as_object().borrow().get("aborted"), Some(Value::Bool(true)));
                    if already {
                        return Ok(Value::Undefined);
                    }
                    let reason = args
                        .first()
                        .cloned()
                        .unwrap_or_else(|| Value::string("AbortError: signal is aborted without reason"));
                    {
                        let mut b = sig.as_object().borrow_mut();
                        b.set("aborted", Value::Bool(true));
                        b.set("reason", reason.clone());
                    }
                    // Build a minimal abort event and dispatch to listeners + onabort.
                    let ev = Value::object();
                    ev.as_object().borrow_mut().set("type", Value::string("abort"));
                    ev.as_object().borrow_mut().set("target", sig.clone());
                    let listeners = match sig.as_object().borrow().get("__l").cloned() {
                        Some(Value::Object(l)) => l.borrow().elements.clone(),
                        _ => vec![],
                    };
                    for cb in listeners {
                        let _ = it.invoke(sig.clone(), cb, vec![ev.clone()]);
                    }
                    if let Some(Value::Function(onabort)) = sig.as_object().borrow().get("onabort").cloned() {
                        let _ = it.invoke(sig.clone(), Value::Function(onabort), vec![ev.clone()]);
                    }
                    Ok(Value::Undefined)
                })))),
            );
            Ok(ctrl)
        }))));
        global.borrow_mut().define("AbortController".to_string(), abort_ctor);

        // navigator
        let navigator = Value::object();
        navigator.as_object().borrow_mut().set("userAgent", Value::string("SwiftForge"));
        navigator.as_object().borrow_mut().set("appVersion", Value::string("4.0"));
        navigator.as_object().borrow_mut().set("language", Value::string("en-US"));
        navigator.as_object().borrow_mut().set("languages", Value::array(vec![Value::string("en-US"), Value::string("en")]));
        navigator.as_object().borrow_mut().set("platform", Value::string("macOS"));
        navigator.as_object().borrow_mut().set("vendor", Value::string(""));
        navigator.as_object().borrow_mut().set("hardwareConcurrency", Value::Number(1.0));
        navigator.as_object().borrow_mut().set("maxTouchPoints", Value::Number(0.0));
        navigator.as_object().borrow_mut().set("onLine", Value::Bool(true));
        navigator.as_object().borrow_mut().set("clipboard", Value::object());
        navigator.as_object().borrow_mut().set("sendBeacon", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Bool(true)))))));
        navigator.as_object().borrow_mut().set("userAgentData", Value::object());
        global.borrow_mut().define("navigator".to_string(), navigator);

        // DOMParser
        let dstate = self.state.clone();
        global.borrow_mut().define("DOMParser".to_string(), Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
            let parser = Value::object();
            let st = dstate.clone();
            parser.as_object().borrow_mut().set("parseFromString", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let html = args.first().map(|v| v.to_string()).unwrap_or_default();
                let doc = Rc::new(RefCell::new(swiftforge_html::parse(&html)));
                // register in shared registry under a fresh docKey
                let key = { let mut docs = st.documents.borrow_mut(); docs.push(doc.clone()); docs.len() - 1 };
                doc.borrow_mut().set_doc_key(key);
                let root = doc.borrow().root();
                let dv = wrap_node_keyed(&doc, key, root);
                dv.as_object().borrow_mut().set("readyState", Value::string("complete"));
                dv.as_object().borrow_mut().set("__isDomParserDoc", Value::Bool(true));
                if let Some(b) = find_tag(&doc.borrow(), "body") { dv.as_object().borrow_mut().set("body", wrap_node_keyed(&doc, key, b)); }
                Ok(dv)
            })))));
            Ok(parser)
        })))));

        // XMLHttpRequest (minimal, synchronous stub: completes with status 200
        // and an empty body; enough for feature detection and app init).
        global.borrow_mut().define("XMLHttpRequest".to_string(), Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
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
                if let Value::Object(o) = xhr { o.borrow_mut().set("readyState", Value::Number(st)); }
            };
            xhr.as_object().borrow_mut().set("open", Value::Function(Rc::new(Function::Native(Box::new(
                move |_i, this, args| {
                    if let Value::Object(o) = &this {
                        let mut o = o.borrow_mut();
                        o.set("__method", args.first().cloned().unwrap_or(Value::string("GET")));
                        o.set("__url", args.get(1).cloned().unwrap_or(Value::string("")));
                        o.set("readyState", Value::Number(1.0));
                    }
                    Ok(Value::Undefined)
                })))));
            xhr.as_object().borrow_mut().set("setRequestHeader", Value::Function(Rc::new(Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined))))));
            xhr.as_object().borrow_mut().set("overrideMimeType", Value::Function(Rc::new(Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined))))));
            xhr.as_object().borrow_mut().set("getResponseHeader", Value::Function(Rc::new(Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Null))))));
            xhr.as_object().borrow_mut().set("getAllResponseHeaders", Value::Function(Rc::new(Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::string("")))))));
            xhr.as_object().borrow_mut().set("abort", Value::Function(Rc::new(Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined))))));
            xhr.as_object().borrow_mut().set("addEventListener", Value::Function(Rc::new(Function::Native(Box::new(
                move |_i, this, args| {
                    if let Value::Object(o) = &this {
                        let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                        let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                        let arr = o.borrow().get("__h").cloned().unwrap_or_else(|| Value::array(Vec::new()));
                        if let Value::Object(a) = &arr { a.borrow_mut().elements.push(Value::array(vec![Value::string(ty), cb])); }
                        o.borrow_mut().set("__h", arr);
                    }
                    Ok(Value::Undefined)
                })))));
            xhr.as_object().borrow_mut().set("removeEventListener", Value::Function(Rc::new(Function::Native(Box::new(
                |_i, _t, _a| Ok(Value::Undefined))))));
            xhr.as_object().borrow_mut().set("send", Value::Function(Rc::new(Function::Native(Box::new(
                move |it, this, _args| {
                    let fire = |it: &mut swiftforge_js::Interpreter, ty: &str| -> swiftforge_js::Result<()> {
                        let ev = Value::object();
                        if let Value::Object(o) = &ev { o.borrow_mut().set("type", Value::string(ty)); }
                        let handlers = if let Value::Object(o) = &this {
                            o.borrow().get("__h").cloned().unwrap_or_else(|| Value::array(Vec::new()))
                        } else { Value::array(Vec::new()) };
                        if let Value::Object(a) = &handlers {
                            for h in a.borrow().elements.clone() {
                                if let Value::Object(p) = &h {
                                    let (hty, cb) = { let b = p.borrow(); (b.elements.first().map(|v| v.to_string()).unwrap_or_default(), b.elements.get(1).cloned().unwrap_or(Value::Undefined)) };
                                    if hty == ty { let _ = it.invoke(this.clone(), cb, vec![ev.clone()]); }
                                }
                            }
                        }
                        let onprop = format!("on{ty}");
                        if let Value::Object(o) = &this {
                            if let Some(cb) = o.borrow().get(&onprop).cloned() {
                                if !matches!(cb, Value::Null | Value::Undefined) { let _ = it.invoke(this.clone(), cb, vec![ev.clone()]); }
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
                })))));
            Ok(xhr)
        })))));

        // Event constructors as globals are native `event_ctor`; also `document.createEvent`.
        // requestAnimationFrame / cancelAnimationFrame (controllable clock).
        let state = self.state.clone();
        global.borrow_mut().define(
            "requestAnimationFrame".to_string(),
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(move |_i, _t, args| {
                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                let id = state.timers.borrow_mut().schedule_raf(cb);
                Ok(Value::Number(id as f64))
            })))),
        );
        let state = self.state.clone();
        global.borrow_mut().define(
            "cancelAnimationFrame".to_string(),
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(move |_i, _t, args| {
                let id = args.first().map(|v| v.to_number()).unwrap_or(0.0) as u64;
                state.timers.borrow_mut().cancel_raf(id);
                Ok(Value::Undefined)
            })))),
        );
        // performance.now() + mark/measure
        let state = self.state.clone();
        let state_now = state.clone();
        let perf = Value::object();
        perf.as_object().borrow_mut().set(
            "now",
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(move |_i, _t, _a| {
                Ok(Value::Number(state_now.perf_start.elapsed().as_secs_f64() * 1000.0))
            })))),
        );
        perf.as_object().borrow_mut().set("mark", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        perf.as_object().borrow_mut().set("measure", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        perf.as_object().borrow_mut().set("clearMarks", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        perf.as_object().borrow_mut().set("clearMeasures", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        perf.as_object().borrow_mut().set("getEntries", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::array(Vec::new())))))));
        perf.as_object().borrow_mut().set("getEntriesByType", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::array(Vec::new())))))));
        perf.as_object().borrow_mut().set("getEntriesByName", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, _a| Ok(Value::array(Vec::new())))))));
        perf.as_object().borrow_mut().set("timeOrigin", Value::Number(state.perf_start.elapsed().as_secs_f64() * 1000.0));
        global.borrow_mut().define("performance".to_string(), perf);

        // window.getComputedStyle - returns a mock CSSStyleDeclaration
        let state = self.state.clone();
        global.borrow_mut().define(
            "getComputedStyle".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let _element = args.first().cloned().unwrap_or(Value::Undefined);
                let _pseudo = args.get(1).cloned().unwrap_or(Value::Undefined);
                // Return a mock CSSStyleDeclaration with getPropertyValue
                let style = Value::object();
                if let Value::Object(o) = &style {
                    o.borrow_mut().set("getPropertyValue", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::string("")))))));
                    o.borrow_mut().set("setProperty", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
                    o.borrow_mut().set("removeProperty", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::string("")))))));
                }
                Ok(style)
            })))),
        );

        // Common browser globals used by framework bundles.
        global.borrow_mut().define("self".to_string(), window.clone());
        global.borrow_mut().define("top".to_string(), window.clone());
        global.borrow_mut().define("parent".to_string(), window.clone());

        for storage_name in ["localStorage", "sessionStorage"] {
            let s = make_storage();
            window.as_object().borrow_mut().set(storage_name, s.clone());
            global.borrow_mut().define(storage_name.to_string(), s);
        }
        let match_media = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, args| {
            let query = args.first().map(|v| v.to_string()).unwrap_or_default();
            let mql = Value::object();
            if let Value::Object(o) = &mql {
                let mut m = o.borrow_mut();
                m.set("matches", Value::Bool(false));
                m.set("media", Value::string(query));
                m.set("onchange", Value::Null);
                let noop = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined)))));
                m.set("addEventListener", noop.clone());
                m.set("removeEventListener", noop.clone());
                m.set("addListener", noop.clone());
                m.set("removeListener", noop);
                m.set("dispatchEvent", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Bool(true)))))));
            }
            Ok(mql)
        }))));
        window.as_object().borrow_mut().set("matchMedia", match_media.clone());
        global.borrow_mut().define("matchMedia".to_string(), match_media);
        let noop_scroll = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined)))));
        for scroll_fn in ["scrollTo", "scrollBy", "scroll"] {
            window.as_object().borrow_mut().set(scroll_fn, noop_scroll.clone());
            global.borrow_mut().define(scroll_fn.to_string(), noop_scroll.clone());
        }
        for scroll_prop in ["scrollX", "scrollY", "pageXOffset", "pageYOffset"] {
            window.as_object().borrow_mut().set(scroll_prop, Value::Number(0.0));
        }
        // WeakMap and WeakSet are distinct: WeakMap has get/set/has/delete,
        // WeakSet has add/has/delete. They must NOT share one object, or
        // core-js feature detection (`new WeakSet().add`) throws. Mutators
        // return the instance so chaining (`set.add(x).add(y)`) works.
        for name in ["WeakMap", "WeakSet"] {
            let obj = Value::object();
            let is_set = name == "WeakSet";
            let noop = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined)))));
            let has = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Bool(false))))));
            let del = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Bool(false))))));
            let ret = obj.clone();
            let chain = Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| Ok(ret.clone())))));
            if let Value::Object(o) = &obj {
                o.borrow_mut().set("has", has);
                o.borrow_mut().set("delete", del);
                if is_set {
                    o.borrow_mut().set("add", chain);
                } else {
                    o.borrow_mut().set("get", noop);
                    o.borrow_mut().set("set", chain);
                }
            }
            let ctor_obj = obj.clone();
            global.borrow_mut().define(name.to_string(), Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| Ok(ctor_obj.clone()))))));
        }
        let sheet = Value::object();
        if let Value::Object(o) = &sheet {
            o.borrow_mut().set("replaceSync", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
            o.borrow_mut().set("insertRule", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Number(0.0)))))));
        }
        global.borrow_mut().define("CSSStyleSheet".to_string(), Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| Ok(sheet.clone()))))));
        let cer = Value::object();
        let st_ce = self.state.clone();
        if let Value::Object(o) = &cer {
            o.borrow_mut().set("define", Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, a| {
                let name = a.first().map(|v| v.to_string()).unwrap_or_default();
                let ctor = a.get(1).cloned().unwrap_or(Value::Undefined);
                it.mark_custom_element(&ctor, &name);
                st_ce.custom_elements.borrow_mut().insert(name, ctor);
                Ok(Value::Undefined)
            })))));
            o.borrow_mut().set("get", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        }
        global.borrow_mut().define("customElements".to_string(), cer);
        for name in ["HTMLElement", "HTMLUnknownElement", "ShadowRoot", "DocumentFragment", "HTMLTemplateElement", "CSSStyleDeclaration", "SVGElement", "Document", "HTMLDivElement", "HTMLInputElement", "HTMLAnchorElement", "HTMLButtonElement", "HTMLUListElement", "HTMLLIElement", "HTMLSpanElement", "HTMLStyleElement"] {
            global.borrow_mut().define(name.to_string(), event_ctor(name));
        }

        // RegExp (small self-built matcher: classes, escapes, quantifiers,
        // anchors, alternation). Real suite code uses `.source`, `.test()`
        // and regex replacement.
        global.borrow_mut().define("RegExp".to_string(), Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(|_i, _t, a| {
            let pattern = a.first().map(|v| v.to_string()).unwrap_or_default();
            let flags = a.get(1).map(|v| v.to_string()).unwrap_or_default();
            let obj = Value::object();
            if let Value::Object(o) = &obj {
                o.borrow_mut().set("__isRegExp", Value::Bool(true));
                o.borrow_mut().set("source", Value::string(pattern.clone()));
                o.borrow_mut().set("flags", Value::string(flags));
                o.borrow_mut().set("lastIndex", Value::Number(0.0));
                o.borrow_mut().set("test", Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(move |_i2, t2, a2| {
                    let src = match &t2 {
                        Value::Object(o) => o.borrow().get("source").map(|v| v.to_string()).unwrap_or_default(),
                        _ => String::new(),
                    };
                    let text = a2.first().map(|v| v.to_string()).unwrap_or_default();
                    Ok(Value::Bool(swiftforge_js::regex::test(&src, &text)))
                })))));
            }
            Ok(obj)
        })))));

        // setTimeout / setInterval / clearTimeout / clearInterval / queueMicrotask
        let state = self.state.clone();
        global.borrow_mut().define("setTimeout".to_string(), Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let cb = args.first().cloned().unwrap_or(Value::Undefined);
            let delay = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
            let id = state.timers.borrow_mut().schedule(delay, None, cb);
            Ok(Value::Number(id as f64))
        })))));
        let state = self.state.clone();
        global.borrow_mut().define("setInterval".to_string(), Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let cb = args.first().cloned().unwrap_or(Value::Undefined);
            let delay = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
            let id = state.timers.borrow_mut().schedule(delay, Some(delay.max(1.0)), cb);
            Ok(Value::Number(id as f64))
        })))));
        let state = self.state.clone();
        global.borrow_mut().define("clearTimeout".to_string(), Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let id = args.first().map(|v| v.to_number()).unwrap_or(0.0) as u64;
            state.timers.borrow_mut().clear(id);
            Ok(Value::Undefined)
        })))));
        let clear_timeout = global.borrow().get("clearTimeout").clone().unwrap_or(Value::Undefined);
        global.borrow_mut().define("clearInterval".to_string(), clear_timeout);
        // queueMicrotask: schedule a 0 timer.
        let state = self.state.clone();
        global.borrow_mut().define("queueMicrotask".to_string(), Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let cb = args.first().cloned().unwrap_or(Value::Undefined);
            state.timers.borrow_mut().schedule(0.0, None, cb);
            Ok(Value::Undefined)
        })))));
        global.borrow_mut().define("alert".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        global.borrow_mut().define("structuredClone".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| Ok(a.first().cloned().unwrap_or(Value::Undefined)))))));
        // Proxy: passthrough (returns the target). TanStack Query uses it to
        // track property access; a passthrough is functionally correct (it just
        // skips the re-render tracking optimization).
        global.borrow_mut().define("Proxy".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, args| {
            Ok(args.first().cloned().unwrap_or(Value::Undefined))
        })))));
        // Reflect: minimal implementation over the interpreter's member access.
        global.borrow_mut().define("Reflect".to_string(), Value::object());

        // jQuery: minimal stub so jQuery/Backbone bundles load. Full jQuery is
        // not implemented; this provides a callable `jQuery`/`$` that returns a
        // chainable object and runs `$(fn)` ready-callbacks synchronously.
        let chain_fn: Value = Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| Ok(this)))));
        let jq_proto = Value::object();
        let jq_methods = [
            "each", "ready", "on", "off", "one", "trigger", "bind", "unbind", "delegate",
            "undelegate", "live", "die", "hover", "toggle", "click", "focus", "blur",
            "change", "submit", "keydown", "keyup", "keypress", "mousedown", "mouseup",
            "mousemove", "mouseenter", "mouseleave", "mouseover", "mouseout", "load",
            "unload", "resize", "scroll", "error", "ajax", "get", "post", "getJSON",
            "getScript", "when", "deferred", "Callbacks", "extend", "noConflict",
            "holdReady", "release", "contains", "unique", "merge", "grep", "map",
            "inArray", "isArray", "isFunction", "isEmptyObject", "isPlainObject",
            "type", "now", "trim", "param", "parseJSON", "parseXML", "parseHTML",
            "makeArray", "globalEval", "css", "attr", "prop", "val", "text", "html",
            "find", "children", "parent", "append", "prepend", "remove", "empty",
            "show", "hide", "fadeIn", "fadeOut", "slideDown", "slideUp", "animate",
            "addClass", "removeClass", "toggleClass", "hasClass", "eq", "first",
            "last", "next", "prev", "siblings", "closest", "filter", "not", "is",
            "has", "slice", "toArray", "get", "pushStack", "end", "add", "addBack",
            "contents", "wrap", "wrapAll", "wrapInner", "unwrap", "replaceWith",
            "replaceAll", "detach", "before", "after", "insertBefore", "insertAfter",
            "appendTo", "prependTo", "clone", "removeAttr", "removeProp", "width",
            "height", "innerWidth", "innerHeight", "outerWidth", "outerHeight",
            "offset", "position", "scrollTop", "scrollLeft", "offsetParent",
            "parents", "parentsUntil", "nextAll", "prevAll", "nextUntil",
            "prevUntil", "contents", "index", "size", "length",
        ];
        let o = jq_proto.as_object();
        let mut b = o.borrow_mut();
        for m in jq_methods {
            b.set(m, chain_fn.clone());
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
        global.borrow_mut().define("jQuery".to_string(), jquery_fn.clone());
        global.borrow_mut().define("$".to_string(), jquery_fn.clone());
        let window_val = global.borrow().get("window");
        if let Some(Value::Object(wo)) = window_val {
            let mut wb = wo.borrow_mut();
            wb.set("jQuery", jquery_fn.clone());
            wb.set("$", jquery_fn.clone());
        }
    }

    /// Nodes that have event handlers (for dispatch registration).
    pub fn add_handler(&self, doc_key: usize, node: NodeId, event_type: String, cb: Value) {
        self.state.handlers.borrow_mut().push((doc_key, node, event_type, cb));
    }
}

/// Construct an event object.
pub fn make_event(ty: &str, options: &Value, class: &str) -> Value {
    let ev = Value::Object(Rc::new(RefCell::new(Object::new(class))));
    ev.as_object().borrow_mut().set("type", Value::string(ty));
    ev.as_object().borrow_mut().set("bubbles", Value::Bool(get_bool(options, "bubbles").unwrap_or(false)));
    ev.as_object().borrow_mut().set("cancelable", Value::Bool(get_bool(options, "cancelable").unwrap_or(false)));
    ev.as_object().borrow_mut().set("target", Value::Null);
    ev.as_object().borrow_mut().set("currentTarget", Value::Null);
    ev.as_object().borrow_mut().set("defaultPrevented", Value::Bool(false));
    ev.as_object().borrow_mut().set("timeStamp", Value::Number(0.0));
    // copy known option keys
    for key in ["detail", "key", "keyCode", "which", "code", "clientX", "clientY", "screenX", "screenY", "button", "deltaX", "deltaY", "deltaZ", "deltaMode", "data", "inputType", "composed"] {
        if let Some(v) = get_opt(options, key) { ev.as_object().borrow_mut().set(key, v); }
    }
    ev
}

fn get_opt(o: &Value, key: &str) -> Option<Value> {
    if let Value::Object(obj) = o { obj.borrow().get(key).cloned() } else { None }
}
fn get_bool(o: &Value, key: &str) -> Option<bool> { get_opt(o, key).map(|v| v.is_truthy()) }

/// Event constructor global.
pub fn event_ctor(class: &str) -> Value {
    let class = class.to_string();
    Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
        let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
        let options = args.get(1).cloned().unwrap_or(Value::Undefined);
        let ev = make_event(&ty, &options, &class);
        // `new CustomEvent(type, {detail})`
        if class == "CustomEvent" { if let Some(d) = get_opt(&options, "detail") { ev.as_object().borrow_mut().set("detail", d); } }
        // initEvent method
        ev.as_object().borrow_mut().set("initEvent", Value::Function(Rc::new(Function::Native(Box::new(|_i, t, a| {
            let ty = a.first().map(|v| v.to_string()).unwrap_or_default();
            t.as_object().borrow_mut().set("type", Value::string(ty));
            t.as_object().borrow_mut().set("bubbles", Value::Bool(a.get(1).map(|v| v.is_truthy()).unwrap_or(false)));
            t.as_object().borrow_mut().set("cancelable", Value::Bool(a.get(2).map(|v| v.is_truthy()).unwrap_or(false)));
            Ok(Value::Undefined)
        })))));
        ev.as_object().borrow_mut().set("preventDefault", Value::Function(Rc::new(Function::Native(Box::new(|_i, t, _a| { t.as_object().borrow_mut().set("defaultPrevented", Value::Bool(true)); Ok(Value::Undefined) })))));
        ev.as_object().borrow_mut().set("stopPropagation", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        ev.as_object().borrow_mut().set("stopImmediatePropagation", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        Ok(ev)
    }))))
}

fn find_tag(d: &Document, tag: &str) -> Option<NodeId> {
    d.descendants(d.root()).into_iter().find(|&id| d.node(id).tag() == Some(tag))
}

/// Convenience: the DOM node class tag, re-exported.
#[allow(dead_code)]
pub const NODE_CLASS: &str = DOM_NODE_CLASS;

fn values_match(a: &swiftforge_js::Value, b: &swiftforge_js::Value) -> bool {
    use swiftforge_js::Value;
    match (a, b) {
        (Value::Function(fa), Value::Function(fb)) => std::rc::Rc::as_ptr(fa) == std::rc::Rc::as_ptr(fb),
        (Value::Object(oa), Value::Object(ob)) => std::rc::Rc::as_ptr(oa) == std::rc::Rc::as_ptr(ob),
        _ => a.to_string() == b.to_string(),
    }
}

/// Qualified attribute name carried by an attribute-mutating DOM method.
fn attribute_name_of(method: &str, args: &[Value]) -> String {
    let idx = if matches!(method, "setAttributeNS" | "removeAttributeNS") { 1 } else { 0 };
    args.get(idx).map(|v| v.to_string()).unwrap_or_default()
}

/// Index of the value argument for a `setAttribute*` call.
fn attribute_value_index(method: &str) -> usize {
    if method == "setAttributeNS" { 2 } else { 1 }
}

/// `(addedNodes, removedNodes)` implied by a childList-mutating method.
fn child_changes(method: &str, args: &[Value], this: &Value) -> (Vec<Value>, Vec<Value>) {
    let nodes = |vs: &[Value]| -> Vec<Value> {
        vs.iter().filter(|v| matches!(v, Value::Object(_))).cloned().collect()
    };
    match method {
        "appendChild" | "insertBefore" => (nodes(&args[..1.min(args.len())]), Vec::new()),
        "append" | "prepend" => (nodes(args), Vec::new()),
        "replaceChildren" => (nodes(args), Vec::new()),
        "replaceChild" => (
            nodes(&args[..1.min(args.len())]),
            nodes(&args[1..2.min(args.len())]),
        ),
        "removeChild" => (Vec::new(), nodes(&args[..1.min(args.len())])),
        "remove" => (Vec::new(), vec![this.clone()]),
        "replaceWith" => (nodes(args), vec![this.clone()]),
        _ => (Vec::new(), Vec::new()),
    }
}

impl Context for WebContext {
    fn get_global(&self, _name: &str) -> Option<Value> { None }

    fn get_prop(&self, object: &Value, key: &str) -> Option<Value> {
        // Identity markers on wrapped DOM nodes (used by the interpreter to
        // distinguish host nodes from plain JS objects).
        if matches!(key, "__nodeId" | "__docKey" | "__tag") {
            if let Value::Object(o) = object {
                return o.borrow().get(key).cloned();
            }
        }
        let node = unwrap_node(object)?;
        let doc_key = unwrap_doc_key(object);
        if key == "shadowRoot" {
            return self.state.shadow_roots.borrow().get(&(doc_key, node)).cloned();
        }

        // iframe nested-document model.
        let tag = self.dom_handle.doc(doc_key).borrow().node(node).tag().unwrap_or("").to_string();
        if tag == "template" && key == "content" {
            let dom = self.dom_handle.doc(doc_key);
            let kids: Vec<swiftforge_dom::NodeId> = { let d = dom.borrow(); d.node(node).children().to_vec() };
            let snapshots: Vec<NodeSnapshot> = {
                let d = dom.borrow();
                kids.iter().map(|&k| snapshot_node(&d, k)).collect()
            };
            let frag_id = dom.borrow_mut().create_element("#fragment");
            {
                let mut d = dom.borrow_mut();
                for s in snapshots { build_snapshot(&mut d, s, frag_id); }
            }
            return Some(wrap_node_keyed(&dom, doc_key, frag_id));
        }
        let is_frame = tag == "iframe";
        if is_frame {
            match key {
                "contentDocument" => { return self.content_document(doc_key, node); }
                "contentWindow" => { return self.content_window(doc_key, node); }
                _ => {}
            }
        }

        // ownerDocument -> the wrapped document for this node's document.
        if key == "ownerDocument" {
            let dom = self.dom_handle.doc(doc_key);
            let root = dom.borrow().root();
            let dv = wrap_node_keyed(&dom, doc_key, root);
            return Some(dv);
        }
        // document.defaultView / ownerDocument.defaultView
        if key == "defaultView" {
            return Some(self.default_view_for(doc_key));
        }
        // body / documentElement on document nodes
        let is_doc = self.dom_handle.doc(doc_key).borrow().node(node).kind() == swiftforge_dom::NodeKind::Document;
        if is_doc {
            match key {
                "body" => { let dom = self.dom_handle.doc(doc_key); let b = find_tag(&dom.borrow(), "body"); return Some(b.map(|n| wrap_node_keyed(&dom, doc_key, n)).unwrap_or(Value::Null)); }
                "head" => { let dom = self.dom_handle.doc(doc_key); let b = find_tag(&dom.borrow(), "head"); return Some(b.map(|n| wrap_node_keyed(&dom, doc_key, n)).unwrap_or(Value::Null)); }
                "documentElement" => { let dom = self.dom_handle.doc(doc_key); let b = dom.borrow().descendants(dom.borrow().root()).into_iter().find(|&id| dom.borrow().node(id).kind() == swiftforge_dom::NodeKind::Element); return Some(b.map(|n| wrap_node_keyed(&dom, doc_key, n)).unwrap_or(Value::Null)); }
                "currentScript" => {
                    let dom = self.dom_handle.doc(doc_key);
                    return Some(match self.state.current_script.get() {
                        Some(id) if doc_key == 0 => wrap_node_keyed(&dom, doc_key, id),
                        _ => Value::Null,
                    });
                }
                "readyState" => { return Some(Value::string("complete")); }
                _ => {}
            }
        }
        // elementFromPoint
        if key == "elementFromPoint" { /* handled as method */ }

        if let Some(inst) = self.state.custom_instances.borrow().get(&(doc_key, node)).cloned() {
            if let Value::Object(o) = &inst {
                let b = o.borrow();
                if let Some(v) = b.get(key) { return Some(v.clone()); }
                let mut proto = b.proto.clone();
                while let Some(Value::Object(p)) = proto {
                    let pb = p.borrow();
                    if let Some(v) = pb.get(key) { return Some(v.clone()); }
                    proto = pb.proto.clone();
                }
            }
        }

        self.dom_handle.get(doc_key, node, key)
    }

    fn set_prop(&self, object: &Value, key: &str, value: Value) -> bool {
        let node = match unwrap_node(object) { Some(n) => n, None => return false };
        let doc_key = unwrap_doc_key(object);
        let tag = self.dom_handle.doc(doc_key).borrow().node(node).tag().unwrap_or("").to_string();
        let is_frame = tag == "iframe";

        if is_frame && key == "src" {
            let src = value.to_string();
            object.as_object().borrow_mut().set("src", Value::string(src.clone()));
            // schedule frame load as a 0 timer; nested scripts run in frame ctx;
            // onload fires after nested scripts complete.
            let state = self.state.clone();
            let obj = object.clone();
            let f = Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
                load_frame(it, &state, &obj, doc_key, node, &src)?;
                Ok(Value::Undefined)
            }))));
            self.state.timers.borrow_mut().schedule(0.0, None, f);
            return true;
        }

        // onload/onerror etc: store on object; don't route to DOM attributes.
        if key.starts_with("on") { return false; }

        let content_key = matches!(key, "textContent" | "nodeValue" | "data" | "innerHTML" | "innerText");
        let pre = if content_key {
            let dom = self.dom_handle.doc(doc_key);
            let d = dom.borrow();
            Some((
                d.node(node).kind(),
                d.text_content(node),
                d.node(node).children().to_vec(),
                d.node(node).parent(),
            ))
        } else { None };

        let result = self.dom_handle.set(doc_key, node, key, value.clone());

        // Content writes are "replace all": they surface as a `childList`
        // record on elements and a `characterData` record on text nodes.
        if let Some((kind, old_text, old_kids, parent)) = pre {
            let (new_text, new_kids) = {
                let dom = self.dom_handle.doc(doc_key);
                let d = dom.borrow();
                (d.text_content(node), d.node(node).children().to_vec())
            };
            if old_text != new_text || old_kids != new_kids {
                let is_text_like = matches!(kind, swiftforge_dom::NodeKind::Text | swiftforge_dom::NodeKind::Comment);
                let rec = Value::object();
                rec.as_object().borrow_mut().set("attributeName", Value::Null);
                rec.as_object().borrow_mut().set("attributeNamespace", Value::Null);

                if is_text_like {
                    let siblings = parent
                        .map(|p| {
                            let dom = self.dom_handle.doc(doc_key);
                            let d = dom.borrow();
                            d.node(p).children().to_vec()
                        })
                        .unwrap_or_default();
                    let pos = siblings.iter().position(|k| *k == node);
                    let (prev, next) = match pos {
                        Some(p) => (
                            if p > 0 { Some(siblings[p - 1]) } else { None },
                            if p + 1 < siblings.len() { Some(siblings[p + 1]) } else { None },
                        ),
                        None => (None, None),
                    };
                    rec.as_object().borrow_mut().set("type", Value::string("characterData"));
                    rec.as_object().borrow_mut().set("oldValue", Value::string(old_text));
                    rec.as_object().borrow_mut().set("addedNodes", Value::array(Vec::new()));
                    rec.as_object().borrow_mut().set("removedNodes", Value::array(Vec::new()));
                    rec.as_object().borrow_mut().set(
                        "previousSibling",
                        prev.map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, k))
                            .unwrap_or(Value::Null),
                    );
                    rec.as_object().borrow_mut().set(
                        "nextSibling",
                        next.map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, k))
                            .unwrap_or(Value::Null),
                    );
                } else {
                    let wrap_all = |ids: &[swiftforge_dom::NodeId]| -> Vec<Value> {
                        ids.iter()
                            .map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, *k))
                            .collect()
                    };
                    // Siblings of the first inserted node (post-mutation), or —
                    // when nothing was inserted — of the first removed one.
                    let (probe_list, probe_ids, _post) = if !new_kids.is_empty() {
                        (&new_kids, &new_kids, true)
                    } else {
                        (&old_kids, &old_kids, false)
                    };
                    let pos = probe_ids.first().and_then(|id| probe_list.iter().position(|k| k == id));
                    let (prev, next) = match pos {
                        Some(p) => (
                            if p > 0 { Some(probe_list[p - 1]) } else { None },
                            if p + 1 < probe_list.len() { Some(probe_list[p + 1]) } else { None },
                        ),
                        None => (None, None),
                    };
                    rec.as_object().borrow_mut().set("type", Value::string("childList"));
                    rec.as_object().borrow_mut().set("oldValue", Value::Null);
                    rec.as_object().borrow_mut().set("removedNodes", Value::array(wrap_all(&old_kids)));
                    rec.as_object().borrow_mut().set("addedNodes", Value::array(wrap_all(&new_kids)));
                    rec.as_object().borrow_mut().set(
                        "previousSibling",
                        prev.map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, k))
                            .unwrap_or(Value::Null),
                    );
                    rec.as_object().borrow_mut().set(
                        "nextSibling",
                        next.map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, k))
                            .unwrap_or(Value::Null),
                    );
                }

                rec.as_object().borrow_mut().set("target", object.clone());

                // Ancestors of the record target, for `subtree` matching.
                let mut anc: Vec<Value> = Vec::new();
                {
                    let dom = self.dom_handle.doc(doc_key);
                    let d = dom.borrow();
                    let mut cur = d.node(node).parent();
                    while let Some(p) = cur {
                        anc.push(Value::Number(p.0 as f64));
                        cur = d.node(p).parent();
                    }
                }
                rec.as_object().borrow_mut().set("ancestors", Value::array(anc));
                swiftforge_js::notify_mutation(rec);
            }
        }
        result
    }

    fn call_method(&self, this: &Value, method: &str, args: Vec<Value>) -> Option<swiftforge_js::Result<Value>> {
        let node = unwrap_node(this)?;
        let doc_key = unwrap_doc_key(this);

        if method == "addEventListener" {
            let event_type = args.first().map(|v| v.to_string()).unwrap_or_default();
            let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
            self.add_handler(doc_key, node, event_type, cb);
            return Some(Ok(Value::Undefined));
        }
        if method == "removeEventListener" {
            let event_type = args.first().map(|v| v.to_string()).unwrap_or_default();
            let cb = args.get(1).cloned();
            let mut handlers = self.state.handlers.borrow_mut();
            handlers.retain(|(k, n, ty, h)| {
                if *k == doc_key && *n == node && ty.as_str() == event_type.as_str() {
                    match &cb { Some(c) => !values_match(c, h), None => true }
                } else { true }
            });
            return Some(Ok(Value::Undefined));
        }
        // document.createEvent
        if method == "createEvent" {
            let ev = make_event("", &Value::Undefined, "Event");
            return Some(Ok(ev));
        }
        // document.elementFromPoint
        if method == "elementFromPoint" { return Some(Ok(Value::Null)); }
        if method == "createTreeWalker" {
            let root_val = args.first().cloned().unwrap_or(Value::Null);
            let filter = args.get(2).cloned().unwrap_or(Value::Undefined);
            let dom = self.dom_handle.doc(doc_key);
            let mut nodes: Vec<Value> = Vec::new();
            if let Some(rid) = crate::dom::unwrap_node(&root_val) {
                let ids = { let d = dom.borrow(); d.descendants(rid) };
                nodes.extend(ids.into_iter().map(|id| wrap_node_keyed(&dom, doc_key, id)));
            }
            let walker = Value::object();
            if let Value::Object(o) = &walker {
                o.borrow_mut().set("currentNode", root_val.clone());
                o.borrow_mut().set("root", root_val.clone());
                o.borrow_mut().set("whatToShow", Value::Number(args.get(1).map(|v| v.to_number()).unwrap_or(1.0)));
                let nodes_next = nodes.clone();
                let nodes_prev = nodes.clone();
                o.borrow_mut().set("nextNode", Value::Function(Rc::new(Function::Native(Box::new(move |it, this, _a| {
                    let cur = match &this { Value::Object(o) => o.borrow().get("currentNode").cloned().unwrap_or(Value::Null), _ => Value::Null };
                    let pos = nodes_next.iter().position(|n| n.strict_eq(&cur)).map(|p| p + 1).unwrap_or(0);
                    for n in nodes_next.iter().skip(pos) {
                        let accept = if matches!(filter, Value::Undefined | Value::Null) { true } else {
                            match it.invoke(Value::Undefined, filter.clone(), vec![n.clone()]) {
                                Ok(v) => v.is_truthy(),
                                Err(_) => true,
                            }
                        };
                        if accept {
                            if let Value::Object(o) = &this { o.borrow_mut().set("currentNode", n.clone()); }
                            return Ok(n.clone());
                        }
                    }
                    if let Value::Object(o) = &this { o.borrow_mut().set("currentNode", Value::Null); }
                    Ok(Value::Null)
                })))));
                let nodes_prev = nodes.clone();
                o.borrow_mut().set("previousNode", Value::Function(Rc::new(Function::Native(Box::new(move |_it, this, _a| {
                    if let Value::Object(o) = &this {
                        let cur = o.borrow().get("currentNode").cloned().unwrap_or(Value::Null);
                        let pos = nodes_prev.iter().position(|n| n.strict_eq(&cur)).unwrap_or(0);
                        if pos > 0 {
                            let n = nodes_prev[pos - 1].clone();
                            o.borrow_mut().set("currentNode", n.clone());
                            return Ok(n);
                        }
                    }
                    Ok(Value::Null)
                })))));
            }
            return Some(Ok(walker));
        }
        if method == "importNode" {
            let src_id = args.first().and_then(crate::dom::unwrap_node);
            let src_key = args.first().map(crate::dom::unwrap_doc_key).unwrap_or(doc_key);
            let dom = self.dom_handle.doc(doc_key);
            let frag_id = dom.borrow_mut().create_element("#fragment");
            if let Some(sid) = src_id {
                let src = self.dom_handle.doc(src_key);
                let snaps: Vec<NodeSnapshot> = {
                    let d = src.borrow();
                    d.node(sid).children().iter().map(|&k| snapshot_node(&d, k)).collect()
                };
                let mut dst = dom.borrow_mut();
                for s in snaps { build_snapshot(&mut dst, s, frag_id); }
            }
            return Some(Ok(wrap_node_keyed(&dom, doc_key, frag_id)));
        }
        if method == "attachShadow" {
            let dom = self.dom_handle.doc(doc_key);
            let nid = dom.borrow_mut().create_element("#shadow-root");
            dom.borrow_mut().append(node, nid);
            let shadow = wrap_node_keyed(&dom, doc_key, nid);
            self.state.shadow_roots.borrow_mut().insert((doc_key, node), shadow.clone());
            return Some(Ok(shadow));
        }
        // click / focus: dispatch a 'click'/'focus' event then noop. click on checkbox toggles.
        if method == "click" {
            // toggle checkbox `checked`
            let dom = self.dom_handle.doc(doc_key);
            let tag = dom.borrow().node(node).tag().unwrap_or("").to_string();
            let ty = dom.borrow().node(node).attributes().get("type").unwrap_or("").to_string();
            if tag == "input" && ty == "checkbox" {
                let cur = dom.borrow().node(node).attributes().get("checked").is_some();
                let now = !cur || dom.borrow().node(node).attributes().get("checked") == Some("true");
                // real checkbox `checked` property vs attribute; track via attribute
                let checked_attr = dom.borrow().node(node).attributes().get("checked").map(|s| s.to_string());
                let currently = checked_attr.as_deref() == Some("true");
                let newval = !currently;
                dom.borrow_mut().node_mut(node).attributes_mut().set("checked".into(), if newval { "true".into() } else { "false".into() });
                let _ = now; let _ = cur;
            }
            return Some(Ok(Value::Undefined));
        }
        if method == "focus" || method == "blur" { return Some(Ok(Value::Undefined)); }

        let is_attr = matches!(
            method,
            "setAttribute" | "removeAttribute" | "setAttributeNS" | "removeAttributeNS"
        );
        let is_child = matches!(
            method,
            "appendChild" | "removeChild" | "insertBefore" | "replaceChild" | "remove"
                | "append" | "prepend" | "replaceChildren" | "replaceWith"
        );
        let mutating = is_attr || is_child;

        // ---- snapshot the state the record must describe *before* mutating ----
        let (parent_before, kids_before) = {
            let dom = self.dom_handle.doc(doc_key);
            let d = dom.borrow();
            (
                d.node(node).parent(),
                if is_child { d.node(node).children().to_vec() } else { Vec::new() },
            )
        };
        let pre_old_value = if is_attr {
            let attr_name = attribute_name_of(method, &args);
            let dom = self.dom_handle.doc(doc_key);
            let d = dom.borrow();
            d.node(node).attributes().get(&attr_name)
                .map(|s| Value::string(s.to_string()))
                .unwrap_or(Value::Null)
        } else { Value::Null };

        // A record is only queued when the DOM actually changes.
        let changed = if !is_attr {
            true
        } else if matches!(method, "removeAttribute" | "removeAttributeNS") {
            !matches!(pre_old_value, Value::Null)
        } else {
            let new_value = args.get(attribute_value_index(method)).cloned().unwrap_or(Value::Undefined);
            match &pre_old_value {
                Value::Null => true,
                old => old.to_string() != new_value.to_string(),
            }
        };

        let result = self.dom_handle.call(doc_key, node, method, args.clone());

        if mutating && changed {
            let rec = Value::object();
            rec.as_object().borrow_mut().set("type", Value::string(if is_attr { "attributes" } else { "childList" }));

            // `remove`/`replaceWith` mutate the *parent*, so the record's target
            // is the parent, not the removed node itself.
            let record_node = if matches!(method, "remove" | "replaceWith") {
                parent_before.unwrap_or(node)
            } else { node };
            rec.as_object().borrow_mut().set(
                "target",
                wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, record_node),
            );

            if is_attr {
                rec.as_object().borrow_mut().set("attributeName", Value::string(attribute_name_of(method, &args)));
                rec.as_object().borrow_mut().set(
                    "attributeNamespace",
                    if matches!(method, "setAttributeNS" | "removeAttributeNS") {
                        match args.first() { Some(v) => v.clone(), None => Value::Null }
                    } else { Value::Null },
                );
                rec.as_object().borrow_mut().set("oldValue", pre_old_value);
                rec.as_object().borrow_mut().set("addedNodes", Value::array(Vec::new()));
                rec.as_object().borrow_mut().set("removedNodes", Value::array(Vec::new()));
            } else {
                rec.as_object().borrow_mut().set("attributeName", Value::Null);
                rec.as_object().borrow_mut().set("attributeNamespace", Value::Null);
                // `oldValue`/`characterDataOldValue` only apply to characterData.
                rec.as_object().borrow_mut().set("oldValue", Value::Null);

                let (mut added, mut removed) = child_changes(method, &args, this);
                if method == "replaceChildren" {
                    removed = kids_before
                        .iter()
                        .map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, *k))
                        .collect();
                }
                rec.as_object().borrow_mut().set("addedNodes", Value::array(added.clone()));
                rec.as_object().borrow_mut().set("removedNodes", Value::array(removed.clone()));

                // Siblings are relative to the first inserted node, or — if
                // nothing was inserted — the first removed node. Insertions are
                // described from the post-mutation child list, removals from
                // the pre-mutation one.
                let probe = added.first().or_else(|| removed.first()).cloned();
                let probe_id = probe.as_ref().and_then(|v| match v {
                    Value::Object(o) => o.borrow().get("__nodeId").map(|n| n.to_number() as u32),
                    _ => None,
                });
                let (siblings, _post) = if !added.is_empty() {
                    let dom = self.dom_handle.doc(doc_key);
                    let d = dom.borrow();
                    (d.node(record_node).children().to_vec(), true)
                } else {
                    (kids_before.clone(), false)
                };
                let (prev, next) = match probe_id.and_then(|id| siblings.iter().position(|k| k.0 == id)) {
                    Some(p) => (
                        if p > 0 { Some(siblings[p - 1]) } else { None },
                        if p + 1 < siblings.len() { Some(siblings[p + 1]) } else { None },
                    ),
                    None => (None, None),
                };
                rec.as_object().borrow_mut().set(
                    "previousSibling",
                    prev.map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, k))
                        .unwrap_or(Value::Null),
                );
                rec.as_object().borrow_mut().set(
                    "nextSibling",
                    next.map(|k| wrap_node_keyed(&self.dom_handle.doc(doc_key), doc_key, k))
                        .unwrap_or(Value::Null),
                );
            }

            // Ancestors of the record target, used for `subtree` matching.
            let mut anc: Vec<Value> = Vec::new();
            {
                let dom = self.dom_handle.doc(doc_key);
                let d = dom.borrow();
                let mut cur = d.node(record_node).parent();
                while let Some(p) = cur {
                    anc.push(Value::Number(p.0 as f64));
                    cur = d.node(p).parent();
                }
            }
            rec.as_object().borrow_mut().set("ancestors", Value::array(anc));
            swiftforge_js::notify_mutation(rec);
        }
        result
    }

    fn get_original_name(&self, module_url: &str, offset: usize) -> Option<String> {
        let sm = self.state.sourcemaps.borrow().get(module_url).cloned()?;
        let src = self.get_module_source(module_url)?;
        // byte offset -> (0-based line, 0-based column)
        let mut line = 0usize;
        let mut col = 0usize;
        for (i, c) in src.char_indices() {
            if i >= offset { break; }
            if c == '\n' { line += 1; col = 0; } else { col += c.len_utf8(); }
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
                    self.state.modules.borrow_mut().insert(spec.to_string(), src.clone());
                    return Some(src);
                }
            }
        }
        // Resolve relative imports of nested-frame scripts from the mirror.
        let root = self.state.mirror_root.borrow().clone();
        if root.is_empty() || root == "." { return None; }
        let path = spec.trim_start_matches("./").trim_start_matches('/').to_string();
        let fetcher = swiftforge_net::FileFetcher::new(&root);
        let src = swiftforge_net::Fetcher::fetch(&fetcher, &path, swiftforge_net::RedirectPolicy::default())
            .ok()?
            .into_resource()
            .text();
        self.state.modules.borrow_mut().insert(spec.to_string(), src.clone());
        Some(src)
    }

    fn create_element(&self, tag: &str) -> Option<Value> {
        let key = self.state.active_doc.get();
        let dom = self.dom_handle.doc(key);
        let nid = dom.borrow_mut().create_element(tag);
        Some(wrap_node_keyed(&dom, key, nid))
    }

    fn node_event_handlers(&self, node: &Value, event_type: &str) -> Vec<swiftforge_js::Value> {
        let nid = match unwrap_node(node) { Some(n) => n, None => return Vec::new() };
        let doc_key = unwrap_doc_key(node);
        let mut ids = vec![nid];
        {
            let dom = self.dom_handle.doc(doc_key);
            let d = dom.borrow();
            let mut cur = d.node(nid).parent();
            while let Some(p) = cur { ids.push(p); cur = d.node(p).parent(); }
        }
        let handlers = self.state.handlers.borrow();
        let mut out = Vec::new();
        for id in ids {
            for (k, n, t, cb) in handlers.iter() {
                if *k == doc_key && *n == id && t == event_type { out.push(cb.clone()); }
            }
        }
        out
    }

    fn pump_event_loop(&self) -> Option<swiftforge_js::Value> {
        if self.state.pump_exhausted.get() {
            return None;
        }
        let remaining = self.state.pump_budget.get();
        if remaining == 0 {
            self.state.pump_exhausted.set(true);
            return None;
        }
        self.state.pump_budget.set(remaining - 1);
        let mut timers = self.state.timers.borrow_mut();
        if let Some(cb) = timers.fire_due() {
            return Some(cb);
        }
        if timers.has_raf() {
            let mut frame = timers.next_frame();
            let first = frame.remove(0);
            for cb in frame {
                timers.schedule_raf(cb);
            }
            return Some(first);
        }
        // Nothing due and no frame pending: jump to the next timer's due time
        // so real `setTimeout` deadlines (timeouts, retries) can be honoured.
        if timers.advance_to_next_due() {
            return timers.fire_due();
        }
        None
    }
}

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
