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
    /// Registered DOM listeners: one record per `addEventListener`, carrying
    /// the node, the type, the callback and the options it was registered with.
    pub handlers: RefCell<Vec<crate::event::Listener>>,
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
    /// Each document's `Selection`, built on first use and returned by both
    /// `document.getSelection()` and `window.getSelection()` of that document
    /// (see `selection.rs`).
    pub(crate) selection: RefCell<std::collections::HashMap<usize, Value>>,
}

/// Record the document's URL: the origin it belongs to, and the `location`
/// fields built from it.
///
/// `history.pushState`/`replaceState` move the document URL without loading a
/// document, so they go through this too — that is what keeps a client-side
/// router's relative links, `fetch` and `location` reads consistent.
pub(crate) fn set_document_url(state: &WebState, url: &str) {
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
}

/// The JS host context.
pub struct WebContext {
    pub state: Rc<WebState>,
    dom_handle: DOMHandle,
}

mod context_impl;
mod events;
mod frames;
mod install;
mod storage;

pub(crate) use events::*;
pub(crate) use frames::*;
pub(crate) use storage::*;
