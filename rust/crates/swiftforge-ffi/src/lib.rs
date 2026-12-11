//! C ABI bridge between the Swift shell and the Rust engine.
//!
//! Design rules (see docs/architecture/bridge.md):
//! - Opaque handles only; never expose Rust types to Swift.
//! - Explicit ownership and destruction.
//! - Errors reported via status codes + a thread-local message buffer.
//! - Thread-confined: every function must be called from the thread that
//!   created the engine. Documented as a precondition.
//!
//! M1 adds local-file loading and a software-rendered pixel buffer that the
//! shell can display. The same pipeline serves fixtures and navigation.

use std::cell::RefCell;
use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;
use std::thread::ThreadId;

use swiftforge_core::{Browser, BrowserConfig, PageId};

mod backend;
use backend::Backend;
mod permission;
pub use permission::*;
mod navigation;
pub use navigation::*;
mod load;
pub use load::*;
mod page;
pub use page::*;
mod inspect;
pub use inspect::*;
mod media;
pub use media::*;
mod frame;
pub use frame::*;
mod download;
pub use download::*;

mod remote;
pub use remote::RemotePage;

/// Opaque engine handle.
pub struct SFEngine {
    browser: Browser,
    /// The service worker registrations this browser owns: one store for every
    /// tab it creates, so a registration outlives the tab that made it
    /// (ADR 0058, D5).
    service_workers: std::sync::Arc<swiftforge_browser::ServiceWorkerStore>,
    /// The worker hosts this browser owns, one process per origin, shared by
    /// every tab: that is what lets a worker outlive the tab that registered it
    /// (ADR 0058, D2). `None` when no host binary is installed, and then the
    /// renderer's own realm answers, as before.
    worker_hosts: Option<std::rc::Rc<swiftforge_browser::worker_host::WorkerHosts>>,
    /// The one Cache Storage every tab and worker host of this browser uses
    /// (ADR 0010). A page and its worker see the same entries.
    cache_store: std::sync::Arc<swiftforge_browser::cache_storage::CacheStore>,
    /// Whether this engine may honor the in-process test escape. Development
    /// and test shells set it; a production binary leaves it false.
    allow_in_process: bool,
    /// The thread that created this engine. Every `sf_*` call must arrive on
    /// it: the handles below are `Rc`/`RefCell` state and a renderer pipe,
    /// none of which is `Send`.
    owner: ThreadId,
}

/// Opaque page handle. Owns the page's document, wherever it runs.
pub struct SFPage {
    id: PageId,
    /// The service worker registrations this page may see: the engine's store,
    /// shared by every tab of this browser, and also installed on an in-process
    /// page so `navigator.serviceWorker` works there (ADR 0058, D5).
    service_workers: std::sync::Arc<swiftforge_browser::ServiceWorkerStore>,
    /// The document, on one side of the process split or the other (ADR 0046).
    /// `None` before a document loads, and on a page whose renderer could not
    /// start (see `failure`).
    backend: Option<Backend>,
    source: Option<Source>,
    /// Session history of URLs/paths and current position.
    history: Vec<String>,
    history_pos: usize,
    /// Why this page has no engine. Production requires a renderer process;
    /// when none can start, every load fails with this message instead of
    /// running the document in the shell process.
    failure: Option<String>,
    /// The host's colour scheme, for the documents this page loads. A remote
    /// renderer keeps its own copy; an in-process page takes it at creation.
    prefers_dark: bool,
    /// The shell's prompt callback for a page in a renderer process, with the
    /// pointer it passed. An in-process page keeps its host in the page's own
    /// state instead, so this stays empty there.
    permission_handler: Option<(SFPermissionCallback, *mut c_void)>,
    /// The thread that created the engine this page belongs to, copied at
    /// `sf_page_create`. A call from any other thread is refused, not run.
    owner: ThreadId,
    /// The load in flight, if one is stepped (ADR 0054). `None` for a page
    /// loaded in one call, and between loads.
    load: Option<crate::load::StagedLoad>,
}

/// Stored page source for re-rendering on resize.
enum Source {
    Html(String),
    Url(String),
}

/// Status codes returned across the FFI boundary.
#[repr(C)]
pub struct SFStatus {
    pub code: i32,
}

const SF_OK: i32 = 0;
const SF_ERR_INVALID_HANDLE: i32 = 1;
const SF_ERR_INVALID_UTF8: i32 = 2;
const SF_ERR_UNIMPLEMENTED: i32 = 3;
const SF_ERR_INTERNAL: i32 = 4;
const SF_ERR_IO: i32 = 5;
const SF_ERR_INVALID_ARG: i32 = 6;
const SF_ERR_WRONG_THREAD: i32 = 7;
/// A load that was stopped (ADR 0054). Not an IO failure: nothing went wrong.
const SF_ERR_CANCELLED: i32 = 8;

thread_local! {
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
}

fn set_error(msg: &str) {
    LAST_ERROR.with(|e| {
        *e.borrow_mut() = CString::new(msg).ok();
    });
}

fn ok() -> SFStatus {
    SFStatus { code: SF_OK }
}

fn err(code: i32, msg: &str) -> SFStatus {
    set_error(msg);
    SFStatus { code }
}

/// Whether the calling thread is the one that created the handle it wants to
/// use. The engine is thread-confined (ADR 0041): its state is `Rc`/`RefCell`
/// and its renderer link is a raw pipe, so a call from another thread would be
/// undefined behaviour rather than a race the type system catches.
fn on_owner_thread(owner: ThreadId) -> bool {
    owner == std::thread::current().id()
}

/// Refuse a call that arrived on a thread that does not own the handle, and
/// record why for `sf_engine_last_error`.
///
/// Nothing is touched: no field is read, no frame is rendered, and a destroy
/// call that fails this check leaves its handle allocated. That leak is
/// deliberate. Dropping an `Rc` or closing a pipe from a foreign thread is the
/// undefined behaviour this guard exists to prevent, so a leak on a broken
/// precondition is the safe answer; the shell calls on one serial thread and
/// never reaches it.
fn wrong_thread(what: &str) -> SFStatus {
    err(
        SF_ERR_WRONG_THREAD,
        &format!("{what}: called from a thread that did not create the engine"),
    )
}

/// Engine configuration passed from Swift. Strings are copied.
#[repr(C)]
pub struct SFEngineConfig {
    pub user_agent: *const c_char,
    pub diagnostics: bool,
}

/// A navigation the embedder must perform, such as a followed link.
///
/// Both strings are borrowed: they stay valid until the next engine call on
/// this thread, and must be copied if kept.
#[repr(C)]
pub struct SFNavigation {
    /// The resolved URL to load.
    pub url: *const c_char,
    /// The referrer policy the navigation named (`no-referrer` for a link with
    /// `rel="noreferrer"`), or null when the document's own policy applies.
    pub referrer_policy: *const c_char,
    /// The link's `target` (`_blank` and friends), or null when it named none.
    pub target: *const c_char,
}

#[no_mangle]
pub extern "C" fn sf_engine_create(config: *const SFEngineConfig) -> *mut SFEngine {
    if config.is_null() {
        set_error("null config");
        return ptr::null_mut();
    }
    let cfg = unsafe { &*config };
    let user_agent = if cfg.user_agent.is_null() {
        String::new()
    } else {
        match unsafe { CStr::from_ptr(cfg.user_agent) }.to_str() {
            Ok(s) => s.to_string(),
            Err(_) => {
                set_error("user_agent not utf-8");
                return ptr::null_mut();
            }
        }
    };
    let browser = Browser::new(BrowserConfig {
        user_agent,
        diagnostics: cfg.diagnostics,
    });
    let service_workers = swiftforge_browser::ServiceWorkerStore::new();
    let cache_store = swiftforge_browser::cache_storage::CacheStore::new();
    let worker_hosts = crate::remote::locate_worker_host().map(|program| {
        swiftforge_browser::worker_host::WorkerHosts::with_program(
            service_workers.clone(),
            program,
            cache_store.clone(),
        )
    });
    Box::into_raw(Box::new(SFEngine {
        browser,
        service_workers,
        cache_store,
        worker_hosts,
        allow_in_process: false,
        owner: std::thread::current().id(),
    }))
}

/// Allow this engine to honor `SF_RENDERER=in-process`. It defaults to false;
/// only a debug/test shell calls this, so a production engine always requires
/// a renderer. This is additive: it does not change `SFEngineConfig`'s layout.
#[no_mangle]
pub extern "C" fn sf_engine_set_in_process_allowed(engine: *mut SFEngine, allowed: bool) {
    if engine.is_null() {
        return;
    }
    if !on_owner_thread(unsafe { (*engine).owner }) {
        wrong_thread("sf_engine_set_in_process_allowed");
        return;
    }
    if let Some(engine) = unsafe { engine.as_mut() } {
        engine.allow_in_process = allowed;
    }
}

#[no_mangle]
/// Free an engine. A call from a thread other than the one that created it is
/// refused with `SF_ERR_WRONG_THREAD` and frees nothing (see `wrong_thread`).
pub extern "C" fn sf_engine_destroy(engine: *mut SFEngine) {
    if engine.is_null() {
        return;
    }
    if !on_owner_thread(unsafe { (*engine).owner }) {
        wrong_thread("sf_engine_destroy");
        return;
    }
    drop(unsafe { Box::from_raw(engine) });
}

/// Free a string an `sf_*` call handed over and asked the caller to own:
/// `sf_page_accessibility_json` and `sf_page_find_json`. A null pointer is a
/// no-op, so the shell can call it unconditionally.
#[no_mangle]
pub extern "C" fn sf_string_free(text: *mut c_char) {
    // No handle, so no thread to compare: freeing a `CString` the engine handed
    // over is safe from any thread, and a shell may free a result where it
    // reads it.
    if !text.is_null() {
        drop(unsafe { CString::from_raw(text) });
    }
}

#[no_mangle]
pub extern "C" fn sf_engine_last_error() -> *const c_char {
    // Reads this thread's own message buffer, so it is safe from any thread;
    // that is also why a cross-thread refusal must be read back on the thread
    // that made the refused call.
    LAST_ERROR.with(|e| match &*e.borrow() {
        Some(s) => s.as_ptr(),
        None => ptr::null(),
    })
}

/// Whether the in-process engine was explicitly requested by a test or
/// development shell. Production never enables `allow_in_process`, so the
/// environment variable is ignored there and a renderer is still required.
fn in_process_requested(engine: &SFEngine) -> bool {
    engine.allow_in_process
        && std::env::var("SF_RENDERER")
            .map(|flag| matches!(flag.to_ascii_lowercase().as_str(), "in-process" | "test"))
            .unwrap_or(false)
}

impl SFPage {
    /// Show the shell every prompt the renderer raised since the last call.
    ///
    /// A renderer page asks its questions in its own process, so a prompt
    /// arrives between two shell calls, not inside one. With no handler the
    /// prompts stay queued: a prompt nobody shows is not a grant, and nothing on
    /// a renderer page is ever allowed by default.
    pub(crate) fn pump_permission_prompts(&mut self) {
        let Some((handler, user_data)) = self.permission_handler else {
            return;
        };
        let (prompts, notifications) = match self.backend.as_mut() {
            Some(backend) => (backend.take_permissions(), backend.take_notifications()),
            None => return,
        };
        for prompt in prompts {
            let feature = CString::new(prompt.feature).unwrap_or_default();
            let origin = CString::new(prompt.origin).unwrap_or_default();
            let detail = CString::new(prompt.detail).unwrap_or_default();
            handler(
                user_data,
                self as *mut SFPage,
                prompt.request_id,
                feature.as_ptr(),
                origin.as_ptr(),
                detail.as_ptr(),
            );
        }
        // A notification the page was already allowed to show needs no answer:
        // it travels through the same handler with request id 0, exactly as an
        // in-process page delivers one.
        for notification in notifications {
            let kind = CString::new(crate::permission::NOTIFICATION_SHOWN).unwrap_or_default();
            let origin = CString::new(notification.origin).unwrap_or_default();
            let detail = CString::new(crate::permission::notification_detail(
                &notification.title,
                &notification.body,
            ))
            .unwrap_or_default();
            handler(
                user_data,
                self as *mut SFPage,
                0,
                kind.as_ptr(),
                origin.as_ptr(),
                detail.as_ptr(),
            );
        }
    }
}

#[no_mangle]
pub extern "C" fn sf_page_create(engine: *mut SFEngine) -> *mut SFPage {
    if engine.is_null() {
        set_error("null engine");
        return ptr::null_mut();
    }
    if !on_owner_thread(unsafe { (*engine).owner }) {
        wrong_thread("sf_page_create");
        return ptr::null_mut();
    }
    let engine = unsafe { &mut *engine };
    let id = engine.browser.create_page();
    // Production requires a renderer process. If it cannot start, the page is
    // left without an engine: every load reports this failure and the document
    // is never run in the shell process. Only a development/test host may opt
    // into the local engine, and only with `SF_RENDERER=in-process`.
    let mut failure = None;
    let backend = if in_process_requested(engine) {
        None
    } else {
        match RemotePage::spawn_with_service_workers(1280, 800, engine.service_workers.clone()) {
            Ok(mut page) => {
                // Every tab of this browser uses the same host processes, so a
                // worker survives this page being closed (ADR 0058, D2).
                if let Some(hosts) = engine.worker_hosts.clone() {
                    page.set_worker_hosts(hosts);
                }
                page.set_cache_store(engine.cache_store.clone());
                Some(Backend::Remote(page))
            }
            Err(e) => {
                let message = format!("renderer unavailable: {e}");
                set_error(&message);
                failure = Some(message);
                None
            }
        }
    };
    Box::into_raw(Box::new(SFPage {
        id,
        service_workers: engine.service_workers.clone(),
        backend,
        source: None,
        history: Vec::new(),
        history_pos: 0,
        failure,
        prefers_dark: false,
        permission_handler: None,
        owner: engine.owner,
        load: None,
    }))
}

#[no_mangle]
/// Close a page. A call from a thread other than the engine's is refused with
/// `SF_ERR_WRONG_THREAD` and frees nothing: both the browser's page slot and the
/// page's own state would be dropped off their thread otherwise.
pub extern "C" fn sf_page_destroy(engine: *mut SFEngine, page: *mut SFPage) -> SFStatus {
    if engine.is_null() || page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null engine or page");
    }
    if !on_owner_thread(unsafe { (*engine).owner })
        || !on_owner_thread(unsafe { (*page).owner })
    {
        return wrong_thread("sf_page_destroy");
    }
    let engine = unsafe { &mut *engine };
    let page_ptr = page;
    let page = unsafe { &*page };
    match engine.browser.destroy_page(page.id) {
        Ok(()) => {
            drop(unsafe { Box::from_raw(page_ptr) });
            ok()
        }
        Err(e) => err(SF_ERR_INVALID_HANDLE, &e.to_string()),
    }
}

/// Set the page viewport, then re-render if a document is loaded.
#[no_mangle]
pub extern "C" fn sf_page_set_viewport(
    engine: *mut SFEngine,
    page: *mut SFPage,
    width: u32,
    height: u32,
    device_scale_factor: f32,
) -> SFStatus {
    if engine.is_null() || page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null engine or page");
    }
    if !on_owner_thread(unsafe { (*engine).owner }) || !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_set_viewport");
    }
    let engine = unsafe { &mut *engine };
    let page = unsafe { &mut *page };
    if let Ok(p) = engine.browser.page_mut(page.id) {
        p.set_viewport(width, height, device_scale_factor);
    }
    // `width`/`height` are CSS pixels (points); the device scale decides how
    // many pixels the frame is rasterized at. A full render costs tens of
    // milliseconds on a real page, so the backend repaints only on a change.
    if let Some(backend) = page.backend.as_mut() {
        backend.resize(width, height, device_scale_factor);
    }
    ok()
}

/// Set the vertical scroll offset (CSS pixels) and re-render.
#[no_mangle]
pub extern "C" fn sf_page_set_scroll(page: *mut SFPage, y: f32) {
    if page.is_null() {
        return;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_set_scroll");
        return;
    }
    let page = unsafe { &mut *page };
    if let Some(backend) = page.backend.as_mut() {
        backend.set_scroll(y);
    }
}

/// Deliver one key to the focused element: a printable character, or a named
/// key such as `Backspace`, `Enter`, `Escape`. Returns whether a text control
/// took it. When a click went into an isolated frame, the key goes there instead
/// of to the page.
#[no_mangle]
pub extern "C" fn sf_page_key(page: *mut SFPage, utf8_key: *const c_char) -> bool {
    if page.is_null() || utf8_key.is_null() {
        return false;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_key");
        return false;
    }
    let key = match unsafe { CStr::from_ptr(utf8_key) }.to_str() {
        Ok(s) => s,
        Err(_) => return false,
    };
    let page = unsafe { &mut *page };
    let consumed = page
        .backend
        .as_mut()
        .map_or(false, |backend| backend.key(key));
    // A key handler that asks for a device must reach the shell now.
    page.pump_permission_prompts();
    consumed
}

/// Write one IME composition update into the focused text control or
/// `contenteditable` host: `utf8_text` replaces the marked text the input
/// method wrote before, and `commit` ends the composition with
/// `compositionend`. Returns whether an editable element took it.
#[no_mangle]
pub extern "C" fn sf_page_composition(
    page: *mut SFPage,
    utf8_text: *const c_char,
    commit: bool,
) -> bool {
    if page.is_null() || utf8_text.is_null() {
        return false;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_composition");
        return false;
    }
    let text = match unsafe { CStr::from_ptr(utf8_text) }.to_str() {
        Ok(s) => s,
        Err(_) => return false,
    };
    let page = unsafe { &mut *page };
    let taken = page
        .backend
        .as_mut()
        .map_or(false, |backend| backend.compose(text, commit));
    // A composition handler that asks for a device must reach the shell now.
    page.pump_permission_prompts();
    taken
}

/// Start or extend a text selection by dragging from `(x0, y0)` to `(x1, y1)`
/// (viewport CSS pixels): the first point is the anchor and the second the
/// focus, so a backwards drag selects backwards. The editable element under the
/// anchor takes focus, and no `click` event fires. Returns whether an editable
/// element took it.
#[no_mangle]
pub extern "C" fn sf_page_select(
    page: *mut SFPage,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
) -> bool {
    if page.is_null() || !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
        return false;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_select");
        return false;
    }
    let page = unsafe { &mut *page };
    page.backend
        .as_mut()
        .map_or(false, |backend| backend.select(x0, y0, x1, y1))
}

/// Extend the current selection to a viewport point, as a Shift+click does:
/// the anchor stays and the focus moves. Returns whether an editable element
/// held a selection to extend.
#[no_mangle]
pub extern "C" fn sf_page_extend_selection(page: *mut SFPage, x: f32, y: f32) -> bool {
    if page.is_null() || !x.is_finite() || !y.is_finite() {
        return false;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_extend_selection");
        return false;
    }
    let page = unsafe { &mut *page };
    page.backend
        .as_mut()
        .map_or(false, |backend| backend.extend_selection(x, y))
}

/// The caret's box in viewport CSS pixels: `(x, y, width, height)`, where an
/// input method points its candidate window. Returns false when no editable
/// element holds the caret, leaving the out values untouched.
#[no_mangle]
pub extern "C" fn sf_page_caret_rect(
    page: *mut SFPage,
    out_x: *mut f32,
    out_y: *mut f32,
    out_width: *mut f32,
    out_height: *mut f32,
) -> bool {
    if page.is_null()
        || out_x.is_null()
        || out_y.is_null()
        || out_width.is_null()
        || out_height.is_null()
    {
        return false;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_caret_rect");
        return false;
    }
    let page = unsafe { &mut *page };
    let Some((x, y, width, height)) = page.backend.as_mut().and_then(|backend| backend.caret_rect())
    else {
        return false;
    };
    unsafe {
        *out_x = x;
        *out_y = y;
        *out_width = width;
        *out_height = height;
    }
    true
}

/// Scroll the isolated cross-site frame under a viewport point by `dy` CSS
/// pixels (a wheel event), clamped to that frame's own content — the box is its
/// viewport. Returns whether a frame took the scroll; when it returns false the
/// caller scrolls the page itself, exactly as before.
#[no_mangle]
pub extern "C" fn sf_page_scroll_child(page: *mut SFPage, x: f32, y: f32, dy: f32) -> bool {
    if page.is_null() || !x.is_finite() || !y.is_finite() || !dy.is_finite() {
        return false;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_scroll_child");
        return false;
    }
    let page = unsafe { &mut *page };
    page.backend
        .as_mut()
        .map_or(false, |backend| backend.scroll_child(x, y, dy))
}

/// Re-run the full pipeline (style, layout, raster) from the current DOM.
///
/// Hosts call this to advance time-based CSS animations. It is an order of
/// magnitude more expensive than `sf_page_set_scroll`, so it must not run per
/// scroll event.
#[no_mangle]
pub extern "C" fn sf_page_render(page: *mut SFPage) {
    if page.is_null() {
        return;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_render");
        return;
    }
    let page = unsafe { &mut *page };
    if let Some(backend) = page.backend.as_mut() {
        backend.render();
    }
    // A debug verifier that found a short damage rect reports it here: this call
    // answers nothing, and a silent stale rectangle is what D7 exists to catch
    // (ADR 0055). Release builds never fill the message in.
    if let Some(message) = page
        .backend
        .as_ref()
        .and_then(|backend| backend.damage_error())
    {
        set_error(message);
    }
    // Rendering is also a renderer's next task: a prompt answered since the
    // last call runs the page's callback here, and a script run by that task
    // can raise a new one. A local page asks through its own host, so this
    // finds nothing to hand over.
    page.pump_permission_prompts();
}

/// Tell the page which colour scheme the host uses, so its
/// `prefers-color-scheme` rules and `matchMedia` follow the system theme. A
/// loaded document repaints under the new scheme; the preference stays for
/// documents loaded later.
#[no_mangle]
pub extern "C" fn sf_page_set_color_scheme(page: *mut SFPage, dark: bool) -> SFStatus {
    if page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page");
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_set_color_scheme");
    }
    let page = unsafe { &mut *page };
    page.prefers_dark = dark;
    let Some(backend) = page.backend.as_mut() else {
        return ok();
    };
    match backend.set_color_scheme(dark) {
        Ok(()) => ok(),
        Err(e) => err(SF_ERR_IO, &e),
    }
}

/// Whether the last render found a running CSS animation.
#[no_mangle]
pub extern "C" fn sf_page_has_animations(page: *mut SFPage) -> bool {
    if page.is_null() {
        return false;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_has_animations");
        return false;
    }
    let page = unsafe { &*page };
    page.backend
        .as_ref()
        .map_or(false, |backend| backend.has_animations())
}

/// Current vertical scroll offset in CSS pixels (0 if no page).
#[no_mangle]
pub extern "C" fn sf_page_scroll_y(page: *mut SFPage) -> f32 {
    if page.is_null() {
        return 0.0;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_scroll_y");
        return 0.0;
    }
    let page = unsafe { &*page };
    page.backend
        .as_ref()
        .map_or(0.0, |backend| backend.scroll_y())
}

/// Full scrollable content height in CSS pixels (0 if no page).
#[no_mangle]
pub extern "C" fn sf_page_content_height(page: *mut SFPage) -> f32 {
    if page.is_null() {
        return 0.0;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_content_height");
        return 0.0;
    }
    let page = unsafe { &*page };
    page.backend
        .as_ref()
        .map_or(0.0, |backend| backend.content_height())
}

