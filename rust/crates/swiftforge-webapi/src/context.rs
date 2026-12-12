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
    bind_dom, build_detached, build_snapshot, snapshot_node, unwrap_doc_key, unwrap_node,
    wrap_node_keyed, DOMHandle, DocRegistry, NodeSnapshot, DOM_NODE_CLASS,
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
        // A value reached through a prototype counts too: a framework error
        // class can put `message`/`stack` on its prototype, not the instance.
        let find = |key: &str| -> Option<Value> {
            if let Some(x) = b.get(key) {
                return Some(x.clone());
            }
            let mut cur = b.proto.clone();
            let mut hops = 0;
            while let Some(Value::Object(node)) = cur {
                let nb = node.borrow();
                if let Some(x) = nb.get(key) {
                    return Some(x.clone());
                }
                cur = nb.proto.clone();
                hops += 1;
                if hops > 64 {
                    break;
                }
            }
            None
        };
        // Own properties besides the error fields still show, so an error that
        // carries `{ code: 204 }` prints the code next to its message.
        let extra: Vec<String> = b
            .keys()
            .iter()
            .filter(|k| !matches!(k.as_str(), "name" | "message" | "stack"))
            .filter_map(|k| b.get(k).map(|val| format!("{k}: {}", console_arg(val))))
            .collect();
        let suffix = if extra.is_empty() {
            String::new()
        } else {
            format!(" {{{}}}", extra.join(", "))
        };
        if let Some(m) = find("message") {
            let mut s = console_arg(&m);
            if let Some(st) = find("stack") {
                let st = console_arg(&st);
                if !st.is_empty() && st != s {
                    s.push('\n');
                    s.push_str(&st);
                }
            }
            return format!("{s}{suffix}");
        }
        if let Some(st) = find("stack") {
            let st = console_arg(&st);
            if !st.is_empty() {
                return format!("{st}{suffix}");
            }
        }
        if extra.is_empty() {
            return "{}".to_string();
        }
        return format!("{{ {} }}", extra.join(", "));
    }
    v.to_string()
}

/// Split an absolute URL into (pathname, search, hash). `search` includes the
/// leading `?` (or is empty); `hash` includes the leading `#` (or is empty).
pub(crate) fn split_url(url: &str) -> (String, String, String) {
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

/// A navigation a document asked for: `location.assign`, `location.href = …`,
/// `reload`, or a form submission. It is a *request*: the embedder (the browser,
/// which owns loading) fetches it, so a frame keeps its own process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationRequest {
    pub url: String,
    pub method: swiftforge_net::Method,
    /// Encoded form body (`post` only).
    pub body: Option<String>,
}

impl NavigationRequest {
    pub fn get(url: impl Into<String>) -> Self {
        NavigationRequest {
            url: url.into(),
            method: swiftforge_net::Method::Get,
            body: None,
        }
    }

    pub fn post(url: impl Into<String>, body: impl Into<String>) -> Self {
        NavigationRequest {
            url: url.into(),
            method: swiftforge_net::Method::Post,
            body: Some(body.into()),
        }
    }
}

/// Resolve a possibly-relative URL `spec` against a document `base` URL.
/// Absolute http(s) URLs pass through; root-relative (`/x`) resolves against
/// the origin; path-relative resolves against the base directory. Non-http
/// bases (e.g. file mirrors) leave `spec` unchanged.
pub(crate) fn resolve_against(base: &str, spec: &str) -> String {
    if spec.starts_with("http://")
        || spec.starts_with("https://")
        || spec.starts_with("data:")
        || spec.starts_with("blob:")
    {
        return spec.to_string();
    }
    if base.is_empty() {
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

thread_local! {
    /// Serial for `WebState::page_id`. A thread runs a page, then the next one,
    /// and every frame document gets a state of its own, so an id is never
    /// reused: an observer stamped with a dead document's id can never match a
    /// document that loads later.
    static NEXT_PAGE_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// A fresh identity for one document (a page, or one frame document).
pub(crate) fn next_page_id() -> u64 {
    NEXT_PAGE_ID.with(|c| {
        let id = c.get();
        c.set(id + 1);
        id
    })
}

/// Shared, reference-counted web state.
pub struct WebState {
    /// This document's identity on the thread. Never reused; the JS interpreter
    /// reads it through `Context::page_identity`.
    pub page_id: u64,
    pub dom: Rc<RefCell<Document>>,
    pub timers: RefCell<TimerQueue>,
    /// Registered DOM listeners: one record per `addEventListener`, carrying
    /// the node, the type, the callback and the options it was registered with.
    pub handlers: RefCell<Vec<crate::event::Listener>>,
    /// Handlers set through `el.onclick = fn` (event handler IDL attributes).
    /// One per node and event type: a second write replaces the first.
    pub handler_props: RefCell<Vec<crate::event::HandlerProp>>,
    /// Registered custom element constructors by tag name.
    pub custom_elements: RefCell<std::collections::HashMap<String, Value>>,
    /// Shadow roots by (docKey, host NodeId).
    pub shadow_roots: RefCell<std::collections::HashMap<(usize, NodeId), Value>>,
    /// Upgraded custom-element instances by (docKey, host NodeId).
    pub custom_instances: RefCell<std::collections::HashMap<(usize, NodeId), Value>>,
    /// A render inserted nodes: newly created custom elements still need their
    /// constructor and `connectedCallback` (Lit creates its children this way).
    pub upgrade_pending: std::cell::Cell<bool>,
    /// Elements made by `createElement` for a registered tag: their constructor
    /// runs before the next property write, as in a browser.
    pub upgrade_queue: RefCell<Vec<(usize, NodeId)>>,
    /// Document currently executing scripts (for custom element creation).
    pub active_doc: std::cell::Cell<usize>,
    /// Captured console output.
    pub console: RefCell<Vec<String>>,
    /// Module sources for ES imports: specifier -> source text.
    pub modules: RefCell<std::collections::HashMap<String, String>>,
    /// Optional network fetcher for on-demand module loading (dynamic import).
    pub fetcher: RefCell<Option<Rc<dyn swiftforge_net::Fetcher>>>,
    /// The transport page `fetch` may run on a worker (ADR 0056, step 2).
    /// `None` keeps the request on this thread.
    pub fetch_dispatch: RefCell<Option<crate::fetch_async::Dispatch>>,
    /// Fetches in flight: the promise each answer settles.
    pub pending_fetches: crate::fetch_async::PendingMap,
    /// The id the next async fetch gets.
    pub next_fetch_id: std::cell::Cell<u64>,
    /// Answers the fetch workers have queued, drained by the next pump.
    pub fetch_done: crate::fetch_async::DoneQueue,
    /// Wakes the page's thread when a fetch worker has an answer: a blocking
    /// `await` sleeps here instead of polling.
    pub fetch_signal: std::sync::Arc<crate::fetch_async::FetchSignal>,
    /// Source maps by module URL (for minified name linking).
    pub sourcemaps: RefCell<std::collections::HashMap<String, crate::sourcemap::SourceMap>>,
    /// window event handlers: (type, callback).
    pub window_handlers: RefCell<Vec<(String, swiftforge_js::Value)>>,
    /// docKey -> document registry (0 = main; >0 nested iframes).
    pub documents: DocRegistry,
    /// Nested iframe frames keyed by (doc_key, iframe NodeId).
    pub frames: RefCell<std::collections::HashMap<(usize, NodeId), Frame>>,
    /// Event loops of the documents this one frames. Same-thread frames share
    /// the embedder's thread, so one pump advances them too; without this an
    /// app inside an iframe never runs its timers or `requestAnimationFrame`.
    /// Nested entries are walked recursively by [`crate::WebContext`]'s pump.
    pub child_loops: RefCell<Vec<Rc<WebState>>>,
    /// Resource root for loading `iframe.src` through a `Fetcher`.
    pub mirror_root: RefCell<String>,
    /// Absolute URL of the loaded document. Used to resolve relative
    /// `fetch()` / dynamic-import specifiers against the page origin.
    pub page_url: RefCell<String>,
    /// The document's `connect-src` policy (`None` when it has none): which
    /// URLs its script may reach with `fetch`.
    pub connect_policy: RefCell<Option<swiftforge_net::csp::ConnectPolicy>>,
    /// Origin of the current document, updated with the page URL. Storage
    /// and (later) policy decisions key off it; `None` before any load.
    pub document_origin: RefCell<Option<swiftforge_origin::Origin>>,
    /// The document's `Referrer-Policy`, when it named one. `fetch` uses it to
    /// decide how much of the page URL travels with a request; `None` means the
    /// engine default (`strict-origin-when-cross-origin`).
    pub referrer_policy: RefCell<Option<swiftforge_origin::ReferrerPolicy>>,
    /// The `window.location` object, kept so `set_page_url` can populate
    /// href/pathname/search/hash once the document URL is known.
    pub location_obj: RefCell<Option<Value>>,
    /// A navigation the document asked for (`location.assign`/`replace`/
    /// `reload`), still unresolved. The embedder owns navigation: it takes this,
    /// resolves it against [`Self::page_url`] and loads it.
    pub pending_navigation: RefCell<Option<NavigationRequest>>,
    /// Monotonic origin for `performance.now()` (real elapsed wall-clock ms,
    /// independent of the virtual timer/RAF clock).
    pub perf_start: std::time::Instant,
    /// Event-loop pump watchdog: the timer fires the whole document may still
    /// spend in [`crate::EventLoop::pump`], whether it runs one module or fifty.
    /// Zero means the allowance is gone; a frame or an event dispatch renews it
    /// ([`WebContext::renew_pump_allowance`]).
    pub pump_budget: std::cell::Cell<u64>,
    /// Timer callbacks fired so far (diagnostics and tests).
    pub pump_fires: std::cell::Cell<u64>,
    /// Overrides [`crate::PUMP_MS`] for this document (hosts and tests); `None`
    /// falls back to `SF_PUMP_MS` and the engine default.
    pub pump_slice: std::cell::Cell<Option<std::time::Duration>>,
    /// Step budget for nested-frame child scripts (watchdog).
    pub child_step_budget: std::cell::Cell<u64>,
    /// Currently executing classic `<script>` element (`document.currentScript`).
    pub current_script: std::cell::Cell<Option<NodeId>>,
    /// Entries in the document's session history (`history.length`).
    pub history_len: std::cell::Cell<u32>,
    /// The `window.history` object, kept so `pushState`/`replaceState` can keep
    /// its `length` and `state` properties true.
    pub history_obj: RefCell<Option<Value>>,
    /// The opaque state object the page stored with its last history entry.
    pub history_state: RefCell<Value>,
    /// Main window value.
    pub window: RefCell<Option<Value>>,
    /// `IntersectionObserver`/`ResizeObserver` registrations (see
    /// `observers.rs`); they hold the callbacks the event loop flushes.
    pub(crate) observers: RefCell<crate::observers::ObserverRegistry>,
    /// The boxes the host last laid out and painted: observers take their
    /// geometry from here, never from a layout of their own.
    pub(crate) layout: RefCell<Option<crate::observers::LayoutSnapshot>>,
    /// The viewport the host lays the page out for. `getComputedStyle` answers
    /// a block element's width from it when no boxes are published yet (a page
    /// that renders in its first script, before the first redraw).
    pub(crate) viewport: std::cell::Cell<(f32, f32)>,
    /// The host's colour scheme (`prefers-color-scheme: dark`). The embedder
    /// sets it from the system setting; `matchMedia` reads it.
    pub prefers_dark: std::cell::Cell<bool>,
    /// Whether the document was served with a same-origin opener policy and a
    /// cross-origin embedder policy together (`swiftforge_origin::isolation`).
    /// Only then is it cross-origin isolated, and only then does
    /// `SharedArrayBuffer` exist for its scripts. False until a navigation says
    /// otherwise, which is what a document with no such headers gets.
    pub cross_origin_isolated: std::cell::Cell<bool>,
    /// The `SharedArrayBuffer` constructor the JS crate installed, kept because
    /// isolation is adopted after the globals are installed: a document that is
    /// not isolated gets `undefined` in that binding, and one later told it is
    /// isolated gets the constructor back.
    pub shared_array_buffer: RefCell<Option<Value>>,
    /// Each document's `Selection`, built on first use and returned by both
    /// `document.getSelection()` and `window.getSelection()` of that document
    /// (see `selection.rs`).
    pub(crate) selection: RefCell<std::collections::HashMap<usize, Value>>,
    /// The document's permission prompts: the host that answers them, the
    /// answers its origin remembered, and the requests still waiting. The state
    /// is the device crate's (`swiftforge_device::Permissions`), reached through
    /// the `Host` trait this state implements in `device_host.rs`.
    pub permissions: RefCell<swiftforge_device::Permissions>,
    /// The output device Web Audio plays through, when the host opened one
    /// (ADR 0078). The renderer cannot open it itself (ADR 0010); a host that
    /// runs the page in its own process installs the sink here.
    pub(crate) audio_output: RefCell<Option<Rc<dyn swiftforge_webaudio::Sink>>>,
    /// The screen a granted `getDisplayMedia` hands the page, when the host
    /// supplied one (ADR 0080). The renderer cannot capture a screen itself.
    pub(crate) display_capture: RefCell<Option<crate::display_capture::DisplayCapture>>,
    /// Canvas backing stores by (docKey, node), and the host's image decoder.
    /// It lives here, not in a `DOMHandle`, because a page has more than one
    /// context over the same state (`InteractivePage` keeps one for the host
    /// and one for the interpreter) and they must see the same pixels.
    pub(crate) canvases: crate::dom::SharedCanvases,
    /// `WebSocket` objects that are still open. Their reader threads queue
    /// messages here, and the event-loop pump delivers them on this thread
    /// (`websocket.rs`).
    pub(crate) sockets: RefCell<Vec<crate::websocket::Binding>>,
    /// The event sources this document holds open (`EventSource`).
    pub(crate) event_sources: RefCell<Vec<crate::event_source::Binding>>,
    /// How this host lends a live body to an event source: a URL in, a reader
    /// out. `None` means the host gives the page no event streams.
    pub(crate) stream_opener:
        RefCell<Option<Rc<dyn Fn(&str) -> Option<Box<dyn std::io::Read + Send>>>>>,
    /// The element in fullscreen, with the document that owns it. One at a
    /// time, as the Fullscreen API says; `swiftforge-device` reads it through
    /// `Host::fullscreen`.
    pub(crate) fullscreen: RefCell<Option<(usize, NodeId)>>,
    /// The document's live workers, each with its own realm (`worker.rs`).
    pub(crate) workers: RefCell<Vec<crate::worker::WorkerBinding>>,
    /// The service worker registrations this page may see, installed by the
    /// process that owns them (a browser, or an embedder that stands in for
    /// one). `None` refuses registration: nothing could answer for a scope
    /// (ADR 0058, D5).
    pub(crate) service_workers: RefCell<Option<Rc<dyn crate::service_worker::ServiceWorkerHost>>>,
    /// `navigator.serviceWorker`, the target a worker's `postMessage` reaches.
    /// `None` until the globals are installed.
    pub(crate) service_worker_target: RefCell<Option<swiftforge_js::Value>>,
}

/// Record the document's URL: the origin it belongs to, and the `location`
/// fields built from it.
///
/// `history.pushState`/`replaceState` move the document URL without loading a
/// document, so they go through this too — that is what keeps a client-side
/// router's relative links, `fetch` and `location` reads consistent.
/// The absolute form of a document URL. A browser's `location.href` is always
/// absolute; an embedder that names a document with a relative path (a mirror's
/// suite page, or a `location.href` written before the page URL is known) would
/// otherwise leave `location.origin` at `null` and make every
/// `new URL(route, location.href)` fail to parse.
pub(crate) fn absolute_document_url(url: &str) -> String {
    let relative = !url.is_empty()
        && !url.contains("://")
        && !url.starts_with("about:")
        && !url.starts_with("data:")
        && !url.starts_with("blob:");
    if relative {
        format!("http://localhost/{}", url.trim_start_matches('/'))
    } else {
        url.to_string()
    }
}

pub(crate) fn set_document_url(state: &WebState, url: &str) {
    if std::env::var("SF_DEBUG_URL").is_ok() {
        eprintln!("SET-URL {url}");
    }
    // A document's URL is absolute in a browser. An embedder that names a
    // document with a relative path (a mirror's suite page, or a frame whose
    // parent had no URL) would otherwise leave `location.origin` at `null` and
    // make every `new URL(route, location.href)` fail to parse, so resolve such
    // a URL against a local origin first.
    let absolute = absolute_document_url(url);
    let url = absolute.as_str();
    *state.page_url.borrow_mut() = url.to_string();
    *state.document_origin.borrow_mut() = if url.is_empty() {
        None
    } else {
        Some(swiftforge_origin::Origin::from_page_url(url))
    };
    if let Some(Value::Object(loc)) = state.location_obj.borrow().clone() {
        let mut b = loc.borrow_mut();
        b.set("href", Value::string(url.to_string()));
        let (path, search, hash) = split_url(url);
        b.set("pathname", Value::string(path));
        b.set("search", Value::string(search));
        b.set("hash", Value::string(hash));
        // The rest of the URL record. Routers resolve their first route against
        // `location.origin`/`href`; a `location` with only `pathname` leaves them
        // unable to build a URL at all.
        let (scheme, rest) = match url.split_once("://") {
            Some((s, r)) => (s, r),
            None => ("", url),
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let (hostname, port) = match authority.rsplit_once(':') {
            Some((h, p)) if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) => (h, p),
            _ => (authority, ""),
        };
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
}

/// The event handler IDL attributes a browser's `window` exposes.
///
/// They are present *before* a page assigns one (`'onhashchange' in window` is
/// `true` in every browser), and feature detection reads exactly that: a router
/// that finds no `onhashchange` falls back to a legacy polling path. The value
/// starts `null`, as in a browser, and an assigned handler is invoked when the
/// engine dispatches the matching event.
pub(crate) const WINDOW_EVENT_HANDLER_ATTRS: &[&str] = &[
    "onabort",
    "onbeforeunload",
    "onblur",
    "onchange",
    "onclick",
    "oncontextmenu",
    "ondblclick",
    "onerror",
    "onfocus",
    "onhashchange",
    "oninput",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onload",
    "onmessage",
    "onmousedown",
    "onmousemove",
    "onmouseup",
    "onoffline",
    "ononline",
    "onpagehide",
    "onpageshow",
    "onpopstate",
    "onresize",
    "onscroll",
    "onstorage",
    "onsubmit",
    "ontouchcancel",
    "ontouchend",
    "ontouchmove",
    "ontouchstart",
    "onunload",
    "onwheel",
];

/// Give a `window` object the handler attributes a browser exposes.
pub(crate) fn install_window_event_handlers(window: &Value) {
    if let Value::Object(o) = window {
        let mut b = o.borrow_mut();
        for name in WINDOW_EVENT_HANDLER_ATTRS {
            if b.get(name).is_none() {
                b.set(*name, Value::Null);
            }
        }
    }
}

/// Mark a `location` object as the document's URL record and remember the
/// window it belongs to: a write to `hash`/`href` is a URL change, not a plain
/// property write, and the `hashchange` it queues fires on that window.
pub(crate) fn mark_location(loc: &Value, window: &Value) {
    if let Value::Object(o) = loc {
        let mut b = o.borrow_mut();
        b.set("__isLocation", Value::Bool(true));
        b.set("__window", window.clone());
    }
}

/// A nested document frame (iframe).
#[derive(Clone)]
pub struct Frame {
    pub document: Rc<RefCell<Document>>,
    pub window: Value,
    pub doc_key: usize,
    pub src: String,
    /// The frame document's URL as the embedding page sees it (its `src`
    /// resolved against the parent's URL), for the same-origin check on
    /// `contentDocument`/`contentWindow`.
    pub url: String,
    /// iframe node (in parent document).
    pub node: NodeId,
    /// parent doc_key.
    pub parent_key: usize,
    /// The frame's global scope: its top-level `var`s and function
    /// declarations. A window read from another realm falls back to this
    /// scope, not to the reader's own globals.
    pub globals: Option<swiftforge_js::runtime::Env>,
}

/// The JS host context.
pub struct WebContext {
    pub state: Rc<WebState>,
    dom_handle: DOMHandle,
}

impl WebContext {
    /// Whether an `EventSource` has an event the page has not seen yet.
    ///
    /// The host asks this before it decides not to draw: a queued event is
    /// news, and the only place it is delivered is a pump the host drives.
    pub fn pending_event_source(&self) -> bool {
        crate::event_source::has_pending(&self.state)
    }

    /// Deliver what the page's sockets and event sources queued, on this
    /// thread and at this task boundary.
    ///
    /// A shell drives a page by drawing frames; a frame is then the only pump a
    /// page gets. Without this an event queued by a reader thread waits for the
    /// next script the page happens to run.
    pub fn poll_sources(&self, interp: &mut Interpreter) -> swiftforge_js::Result<()> {
        crate::websocket::poll(interp, &self.state)?;
        crate::event_source::poll(interp, &self.state)?;
        Ok(())
    }
}

impl WebContext {
    /// Install the host's image decoder for `drawImage`: it answers straight
    /// RGBA for a source the engine already has (`data:` URLs and responses the
    /// host cached). The engine never fetches for a canvas itself.
    pub fn set_canvas_image_decoder(
        &self,
        decoder: crate::dom::ImageDecoder,
    ) {
        self.dom_handle.set_image_decoder(decoder);
    }

    /// Straight-RGBA snapshots of the main document's canvases, keyed by node
    /// and carrying the version the drawing state was at. The host paints them
    /// inside the element's box; nothing here lays out.
    pub fn canvas_snapshots(&self) -> Vec<(swiftforge_dom::NodeId, u32, u32, u64, Vec<u8>)> {
        self.dom_handle.canvas_snapshots()
    }
}

mod context_impl;
mod events;
mod frames;
pub(crate) mod install;
mod storage;
pub(crate) mod media_state;
mod video_frames;

pub(crate) use events::*;
pub(crate) use frames::*;
pub(crate) use storage::*;
