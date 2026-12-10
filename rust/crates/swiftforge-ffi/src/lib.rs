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
use swiftforge_page::{InteractivePage, Viewport};

mod permission;
pub use permission::*;
mod navigation;
pub use navigation::*;
mod page;
pub use page::*;
mod inspect;
pub use inspect::*;
mod download;
pub use download::*;

mod remote;
use remote::RemotePage;

/// Opaque engine handle.
pub struct SFEngine {
    browser: Browser,
    /// Whether this engine may honor the in-process test escape. Development
    /// and test shells set it; a production binary leaves it false.
    allow_in_process: bool,
    /// The thread that created this engine. Every `sf_*` call must arrive on
    /// it: the handles below are `Rc`/`RefCell` state and a renderer pipe,
    /// none of which is `Send`.
    owner: ThreadId,
}

/// Opaque page handle. Owns the interactive page (DOM + JS + render).
pub struct SFPage {
    id: PageId,
    /// The in-process engine, when the page runs locally.
    page: Option<InteractivePage>,
    /// The out-of-process engine. Production always has one; only tests opt
    /// into the in-process engine.
    remote: Option<RemotePage>,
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
    Box::into_raw(Box::new(SFEngine {
        browser,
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
        let Some(renderer) = self.remote.as_mut() else {
            return;
        };
        for prompt in renderer.take_permissions() {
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
    let remote = if in_process_requested(engine) {
        None
    } else {
        match RemotePage::spawn(1280, 800) {
            Ok(page) => Some(page),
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
        page: None,
        remote,
        source: None,
        history: Vec::new(),
        history_pos: 0,
        failure,
        prefers_dark: false,
        permission_handler: None,
        owner: engine.owner,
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
    if let Some(renderer) = &mut page.remote {
        renderer.resize(width, height);
        return ok();
    }
    // Resize support: re-render at the new size. Only when it really changed —
    // a full render costs tens of milliseconds on a real page, and hosts call
    // this every frame.
    if let Some(ip) = &mut page.page {
        let viewport = Viewport {
            width: width as f32,
            height: height as f32,
        };
        // `width`/`height` are CSS pixels (points); the device scale decides
        // how many pixels the frame is rasterized at. macOS reports 2 on a
        // Retina display, 1 elsewhere.
        let scale = if device_scale_factor.is_finite() && (1.0..=3.0).contains(&device_scale_factor) {
            device_scale_factor
        } else {
            1.0
        };
        if ip.viewport() != viewport || ip.device_scale() != scale {
            ip.set_viewport(viewport);
            ip.set_device_scale(scale);
            ip.render();
        }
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
    if let Some(renderer) = &mut page.remote {
        renderer.scroll_to(y);
        return;
    }
    if let Some(ip) = &mut page.page {
        // Fast path: re-translate and re-rasterize the cached layout instead of
        // re-running style and layout for every wheel event.
        ip.scroll_to(y);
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
    if let Some(renderer) = &mut page.remote {
        let consumed = renderer.key(key);
        page.pump_permission_prompts();
        return consumed;
    }
    if let Some(ip) = &mut page.page {
        let before = ip.dom_signature();
        let consumed = ip.key(key);
        if ip.dom_signature() != before {
            ip.render();
        }
        return consumed;
    }
    false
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
    match &mut page.remote {
        Some(renderer) => renderer.scroll_child(x, y, dy),
        None => false,
    }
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
    if let Some(renderer) = &mut page.remote {
        renderer.render();
        // Rendering is also the renderer's next task: a prompt answered since
        // the last call runs the page's callback here, and a script run by that
        // task can raise a new one.
        page.pump_permission_prompts();
        return;
    }
    if let Some(ip) = &mut page.page {
        ip.render();
    }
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
    if let Some(renderer) = &mut page.remote {
        return match renderer.set_color_scheme(dark) {
            Ok(()) => ok(),
            Err(e) => err(SF_ERR_IO, &e),
        };
    }
    if let Some(ip) = &mut page.page {
        ip.set_prefers_dark(dark);
        ip.render();
    }
    ok()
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
    let page = unsafe { &mut *page };
    if let Some(renderer) = &mut page.remote {
        return renderer.has_animations();
    }
    page.page.as_ref().map(|p| p.has_animations()).unwrap_or(false)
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
    let page = unsafe { &mut *page };
    if let Some(renderer) = &mut page.remote {
        return renderer.scroll_y();
    }
    page.page.as_ref().map(|p| p.scroll_y()).unwrap_or(0.0)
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
    let page = unsafe { &mut *page };
    if let Some(renderer) = &mut page.remote {
        return renderer.content_height();
    }
    page.page.as_ref().map(|p| p.content_height()).unwrap_or(0.0)
}

