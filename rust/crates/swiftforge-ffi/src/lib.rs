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
use std::ffi::{c_char, CStr, CString};
use std::ptr;

use swiftforge_core::{Browser, BrowserConfig, PageId};
use swiftforge_page::{InteractivePage, Viewport};

/// Opaque engine handle.
pub struct SFEngine {
    browser: Browser,
    /// In-memory bookmarks: (title, url).
    bookmarks: Vec<(String, String)>,
}

/// Opaque page handle. Owns the interactive page (DOM + JS + render).
pub struct SFPage {
    id: PageId,
    page: Option<InteractivePage>,
    source: Option<Source>,
    /// Session history of URLs/paths and current position.
    history: Vec<String>,
    history_pos: usize,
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

/// Engine configuration passed from Swift. Strings are copied.
#[repr(C)]
pub struct SFEngineConfig {
    pub user_agent: *const c_char,
    pub diagnostics: bool,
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
    Box::into_raw(Box::new(SFEngine { browser, bookmarks: Vec::new() }))
}

#[no_mangle]
pub extern "C" fn sf_engine_destroy(engine: *mut SFEngine) {
    if !engine.is_null() {
        drop(unsafe { Box::from_raw(engine) });
    }
}

#[no_mangle]
pub extern "C" fn sf_engine_last_error() -> *const c_char {
    LAST_ERROR.with(|e| match &*e.borrow() {
        Some(s) => s.as_ptr(),
        None => ptr::null(),
    })
}

#[no_mangle]
pub extern "C" fn sf_page_create(engine: *mut SFEngine) -> *mut SFPage {
    if engine.is_null() {
        set_error("null engine");
        return ptr::null_mut();
    }
    let engine = unsafe { &mut *engine };
    let id = engine.browser.create_page();
    Box::into_raw(Box::new(SFPage {
        id,
        page: None,
        source: None,
        history: Vec::new(),
        history_pos: 0,
    }))
}

#[no_mangle]
pub extern "C" fn sf_page_destroy(engine: *mut SFEngine, page: *mut SFPage) -> SFStatus {
    if engine.is_null() || page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null engine or page");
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
    let engine = unsafe { &mut *engine };
    let page = unsafe { &mut *page };
    if let Ok(p) = engine.browser.page_mut(page.id) {
        p.set_viewport(width, height, device_scale_factor);
    }
    // Resize support: re-render at the new size. Only when it really changed —
    // a full render costs tens of milliseconds on a real page, and hosts call
    // this every frame.
    if let Some(ip) = &mut page.page {
        let viewport = Viewport {
            width: width as f32,
            height: height as f32,
        };
        if ip.viewport() != viewport {
            ip.set_viewport(viewport);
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
    let page = unsafe { &mut *page };
    if let Some(ip) = &mut page.page {
        // Fast path: re-translate and re-rasterize the cached layout instead of
        // re-running style and layout for every wheel event.
        ip.scroll_to(y);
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
    let page = unsafe { &mut *page };
    if let Some(ip) = &mut page.page {
        ip.render();
    }
}

/// Whether the last render found a running CSS animation.
#[no_mangle]
pub extern "C" fn sf_page_has_animations(page: *mut SFPage) -> bool {
    if page.is_null() {
        return false;
    }
    unsafe { &*page }
        .page
        .as_ref()
        .map(|p| p.has_animations())
        .unwrap_or(false)
}

/// Current vertical scroll offset in CSS pixels (0 if no page).
#[no_mangle]
pub extern "C" fn sf_page_scroll_y(page: *mut SFPage) -> f32 {
    if page.is_null() {
        return 0.0;
    }
    unsafe { &*page }.page.as_ref().map(|p| p.scroll_y()).unwrap_or(0.0)
}

/// Full scrollable content height in CSS pixels (0 if no page).
#[no_mangle]
pub extern "C" fn sf_page_content_height(page: *mut SFPage) -> f32 {
    if page.is_null() {
        return 0.0;
    }
    unsafe { &*page }.page.as_ref().map(|p| p.content_height()).unwrap_or(0.0)
}

/// Navigate to a URL. M1 supports `file://` URLs to local HTML fixtures.
/// Other schemes report unimplemented.
#[no_mangle]
pub extern "C" fn sf_page_load_url(
    engine: *mut SFEngine,
    page: *mut SFPage,
    utf8_url: *const c_char,
) -> SFStatus {
    if engine.is_null() || page.is_null() || utf8_url.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null engine, page, or url");
    }
    let url = match unsafe { CStr::from_ptr(utf8_url) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(SF_ERR_INVALID_UTF8, "url not utf-8"),
    };
    let page = unsafe { &mut *page };

    if let Some(path) = url.strip_prefix("file://") {
        return load_file(page, path);
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        return load_http(page, url);
    }
    err(
        SF_ERR_UNIMPLEMENTED,
        "only file://, http:// and https:// URLs are supported",
    )
}

/// Navigate to an HTTP(S) URL, loading subresources, then render.
fn load_http(page: &mut SFPage, url: &str) -> SFStatus {
    let vp = page
        .page
        .as_ref()
        .and_then(|p| p.canvas().map(|c| Viewport {
            width: c.width as f32,
            height: c.height as f32,
        }))
        .unwrap_or(Viewport {
            width: 1280.0,
            height: 800.0,
        });
    let fetcher = swiftforge_net::UreqFetcher::new();
    match swiftforge_page::navigate(&fetcher, url, vp) {
        Ok((ip, report)) => {
            if let Some(first) = report.failed.into_iter().next() {
                set_error(&format!("subresource error: {first}"));
            }
            page.page = Some(ip);
            page.source = Some(Source::Url(url.to_string()));
            ok()
        }
        Err(e) => err(SF_ERR_IO, &e),
    }
}

/// Load a local HTML file (path is a filesystem path, not a file:// URL).
#[no_mangle]
pub extern "C" fn sf_page_load_file(
    _engine: *mut SFEngine,
    page: *mut SFPage,
    utf8_path: *const c_char,
) -> SFStatus {
    if page.is_null() || utf8_path.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page or path");
    }
    let path = match unsafe { CStr::from_ptr(utf8_path) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(SF_ERR_INVALID_UTF8, "path not utf-8"),
    };
    let page = unsafe { &mut *page };
    load_file(page, path)
}

fn load_file(page: &mut SFPage, path: &str) -> SFStatus {
    let html = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => return err(SF_ERR_IO, &format!("cannot read {path}: {e}")),
    };
    let vp = page
        .page
        .as_ref()
        .and_then(|p| p.canvas().map(|c| Viewport {
            width: c.width as f32,
            height: c.height as f32,
        }))
        .unwrap_or(Viewport {
            width: 1280.0,
            height: 800.0,
        });
    let mut ip = InteractivePage::new(&html, vp);
    // Execute inline scripts, then render.
    let errors = ip.run_inline_scripts();
    if let Some(first) = errors.into_iter().next() {
        set_error(&format!("script error: {first}"));
    }
    ip.render();
    page.page = Some(ip);
    page.source = Some(Source::Html(html));
    page.commit_history(path);
    ok()
}

/// The width of the rendered surface in pixels, or 0 if nothing rendered.
#[no_mangle]
pub extern "C" fn sf_page_width(page: *mut SFPage) -> u32 {
    if page.is_null() {
        return 0;
    }
    unsafe { &*page }
        .page
        .as_ref()
        .and_then(|p| p.canvas().map(|c| c.width as u32))
        .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn sf_page_height(page: *mut SFPage) -> u32 {
    if page.is_null() {
        return 0;
    }
    unsafe { &*page }
        .page
        .as_ref()
        .and_then(|p| p.canvas().map(|c| c.height as u32))
        .unwrap_or(0)
}

/// Copy the rendered RGBA pixels into `out` (must be width*height*4 bytes).
/// Returns the number of bytes copied, or 0 on error.
#[no_mangle]
pub extern "C" fn sf_page_copy_pixels(
    page: *mut SFPage,
    out: *mut u8,
    out_len: usize,
) -> usize {
    if page.is_null() || out.is_null() {
        return 0;
    }
    let page = unsafe { &*page };
    if let Some(ip) = &page.page {
        if let Some(c) = ip.canvas() {
            let n = c.pixels.len().min(out_len);
            unsafe { std::ptr::copy_nonoverlapping(c.pixels.as_ptr(), out, n) };
            return n;
        }
    }
    0
}

#[no_mangle]
pub extern "C" fn sf_page_node_count(page: *mut SFPage) -> usize {
    if page.is_null() {
        return 0;
    }
    unsafe { &*page }
        .page
        .as_ref()
        .map(|p| p.node_count())
        .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn sf_page_display_items(page: *mut SFPage) -> usize {
    if page.is_null() {
        return 0;
    }
    unsafe { &*page }
        .page
        .as_ref()
        .map(|p| p.display_items())
        .unwrap_or(0)
}

/// Poll engine events. M1: no events yet; present for ABI stability.
#[no_mangle]
pub extern "C" fn sf_engine_poll_events(engine: *mut SFEngine) -> SFStatus {
    if engine.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null engine");
    }
    ok()
}

impl SFPage {
    fn commit_history(&mut self, url: &str) {
        self.history.truncate(self.history_pos + 1);
        self.history.push(url.to_string());
        self.history_pos = self.history.len() - 1;
    }
}

/// Go back in history. Returns 0 on success, 1 if cannot go back.
#[no_mangle]
pub extern "C" fn sf_page_go_back(engine: *mut SFEngine, page: *mut SFPage) -> SFStatus {
    if engine.is_null() || page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null engine or page");
    }
    let page = unsafe { &mut *page };
    if page.history_pos == 0 {
        return err(SF_ERR_UNIMPLEMENTED, "cannot go back");
    }
    page.history_pos -= 1;
    let target = page.history[page.history_pos].clone();
    let saved = (page.history.clone(), page.history_pos);
    let st = load_target(page, &target);
    page.history = saved.0;
    page.history_pos = saved.1;
    st
}

/// Go forward in history.
#[no_mangle]
pub extern "C" fn sf_page_go_forward(engine: *mut SFEngine, page: *mut SFPage) -> SFStatus {
    if engine.is_null() || page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null engine or page");
    }
    let page = unsafe { &mut *page };
    if page.history_pos + 1 >= page.history.len() {
        return err(SF_ERR_UNIMPLEMENTED, "cannot go forward");
    }
    page.history_pos += 1;
    let target = page.history[page.history_pos].clone();
    let saved = (page.history.clone(), page.history_pos);
    let st = load_target(page, &target);
    page.history = saved.0;
    page.history_pos = saved.1;
    st
}

/// Load a URL/path without touching history.
fn load_target(page: &mut SFPage, target: &str) -> SFStatus {
    if target.starts_with("http://") || target.starts_with("https://") {
        load_http(page, target)
    } else {
        load_file(page, target)
    }
}

#[no_mangle]
pub extern "C" fn sf_page_can_go_back(page: *mut SFPage) -> bool {
    if page.is_null() { return false; }
    unsafe { &*page }.history_pos > 0
}

#[no_mangle]
pub extern "C" fn sf_page_can_go_forward(page: *mut SFPage) -> bool {
    if page.is_null() { return false; }
    let p = unsafe { &*page };
    p.history_pos + 1 < p.history.len()
}

#[no_mangle]
pub extern "C" fn sf_page_history_len(page: *mut SFPage) -> usize {
    if page.is_null() { return 0; }
    unsafe { &*page }.history.len()
}

/// Add a bookmark (title, url). Returns the new count.
#[no_mangle]
pub extern "C" fn sf_engine_add_bookmark(
    engine: *mut SFEngine,
    utf8_title: *const c_char,
    utf8_url: *const c_char,
) -> usize {
    if engine.is_null() || utf8_title.is_null() || utf8_url.is_null() {
        return 0;
    }
    let title = unsafe { CStr::from_ptr(utf8_title) }.to_string_lossy().into_owned();
    let url = unsafe { CStr::from_ptr(utf8_url) }.to_string_lossy().into_owned();
    let engine = unsafe { &mut *engine };
    engine.bookmarks.push((title, url));
    engine.bookmarks.len()
}

#[no_mangle]
pub extern "C" fn sf_engine_bookmark_count(engine: *mut SFEngine) -> usize {
    if engine.is_null() { return 0; }
    unsafe { &*engine }.bookmarks.len()
}

#[no_mangle]
pub extern "C" fn sf_engine_page_count(engine: *mut SFEngine) -> usize {
    if engine.is_null() {
        return 0;
    }
    unsafe { &*engine }.browser.page_count()
}

/// Return the page's text runs as a JSON string (for CoreText rasterization).
/// The returned pointer is a thread-local buffer valid until the next FFI call;
/// do not free it. Returns null if no page is loaded.
#[no_mangle]
pub extern "C" fn sf_page_text_runs_json(page: *mut SFPage) -> *const c_char {
    thread_local! {
        static BUF: std::cell::RefCell<Option<CString>> = const { std::cell::RefCell::new(None) };
    }
    if page.is_null() {
        return ptr::null();
    }
    let json = match &unsafe { &*page }.page {
        Some(p) => p.text_runs_json(),
        None => return ptr::null(),
    };
    BUF.with(|b| {
        *b.borrow_mut() = CString::new(json).ok();
        b.borrow().as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null())
    })
}

/// Dispatch a DOM event (e.g. "click") to a node id, then re-render.
#[no_mangle]
pub extern "C" fn sf_page_dispatch_event(
    page: *mut SFPage,
    node_id: u32,
    utf8_type: *const c_char,
) -> SFStatus {
    if page.is_null() || utf8_type.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page or type");
    }
    let ty = match unsafe { CStr::from_ptr(utf8_type) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(SF_ERR_INVALID_UTF8, "type not utf-8"),
    };
    let page = unsafe { &mut *page };
    if let Some(ip) = &mut page.page {
        ip.dispatch(node_id, ty);
        ip.render();
    }
    ok()
}

/// Hit-test a viewport point (CSS px) and follow links: dispatches a `click`
/// on the element under the point and returns the resolved URL of the nearest
/// `<a href>` as a UTF-8 string, or null when the click was not on a link.
#[no_mangle]
pub extern "C" fn sf_page_click(page: *mut SFPage, x: f32, y: f32) -> *const c_char {
    thread_local! {
        static BUF: std::cell::RefCell<Option<CString>> = const { std::cell::RefCell::new(None) };
    }
    if page.is_null() || !x.is_finite() || !y.is_finite() {
        return ptr::null();
    }
    let page = unsafe { &mut *page };
    let url = if let Some(ip) = &mut page.page {
        let before = ip.dom_signature();
        let target = ip.click_at(x, y);
        // Only pay for a full re-render when a click handler actually changed
        // the document; clicks on static content need no repaint.
        if ip.dom_signature() != before {
            ip.render();
        }
        target
    } else {
        None
    };
    BUF.with(|b| {
        *b.borrow_mut() = url.and_then(|u| CString::new(u).ok());
        b.borrow().as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null())
    })
}

/// Evaluate a script string in the page, then re-render. On error, returns
/// SF_ERR_INTERNAL and sets the last error message.
#[no_mangle]
pub extern "C" fn sf_page_eval(page: *mut SFPage, utf8_src: *const c_char) -> SFStatus {
    if page.is_null() || utf8_src.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page or source");
    }
    let src = match unsafe { CStr::from_ptr(utf8_src) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(SF_ERR_INVALID_UTF8, "source not utf-8"),
    };
    let page = unsafe { &mut *page };
    if let Some(ip) = &mut page.page {
        match ip.run_script(src) {
            Ok(_) => {
                ip.render();
                ok()
            }
            Err(e) => err(SF_ERR_INTERNAL, &e),
        }
    } else {
        err(SF_ERR_INVALID_HANDLE, "no page loaded")
    }
}

/// Evaluate a script and return its numeric result (e.g. a node id). Returns
/// 0 on error (check `sf_engine_last_error`).
#[no_mangle]
pub extern "C" fn sf_page_eval_number(page: *mut SFPage, utf8_src: *const c_char) -> f64 {
    if page.is_null() || utf8_src.is_null() {
        return 0.0;
    }
    let src = match unsafe { CStr::from_ptr(utf8_src) }.to_str() {
        Ok(s) => s,
        Err(_) => return 0.0,
    };
    let page = unsafe { &mut *page };
    if let Some(ip) = &mut page.page {
        match ip.run_script(src) {
            Ok(v) => v.to_number(),
            Err(e) => {
                set_error(&e);
                0.0
            }
        }
    } else {
        0.0
    }
}

/// Evaluate JS and return the string result (thread-local buffer; do not free).
#[no_mangle]
pub extern "C" fn sf_page_eval_string(page: *mut SFPage, utf8_src: *const c_char) -> *const c_char {
    thread_local! {
        static BUF: std::cell::RefCell<Option<CString>> = const { std::cell::RefCell::new(None) };
    }
    if page.is_null() || utf8_src.is_null() {
        return ptr::null();
    }
    let src = match unsafe { CStr::from_ptr(utf8_src) }.to_str() {
        Ok(s) => s,
        Err(_) => return ptr::null(),
    };
    let page = unsafe { &mut *page };
    let out = if let Some(ip) = &mut page.page {
        match ip.run_script(src) {
            Ok(v) => v.to_string(),
            Err(e) => { set_error(&e); String::new() }
        }
    } else { String::new() };
    BUF.with(|b| {
        *b.borrow_mut() = CString::new(out).ok();
        b.borrow().as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null())
    })
}

/// Return the current page state as a stable string, or null on error.
#[no_mangle]
pub extern "C" fn sf_page_state(engine: *mut SFEngine, page: *mut SFPage) -> *const c_char {
    if engine.is_null() || page.is_null() {
        set_error("null engine or page");
        return ptr::null();
    }
    let engine = unsafe { &*engine };
    let page = unsafe { &*page };
    match engine.browser.page(page.id) {
        Ok(p) => state_cstr(p.state().as_str()).unwrap_or(ptr::null()),
        Err(e) => {
            set_error(&e.to_string());
            ptr::null()
        }
    }
}

fn state_cstr(label: &str) -> Option<*const c_char> {
    let s: &'static CStr = match label {
        "created" => c"created",
        "navigating" => c"navigating",
        "receiving_response" => c"receiving_response",
        "parsing" => c"parsing",
        "dom_ready" => c"dom_ready",
        "styles_layout" => c"styles_layout",
        "load_complete" => c"load_complete",
        "interactive" => c"interactive",
        "suspended" => c"suspended",
        "closed" => c"closed",
        _ => return None,
    };
    Some(s.as_ptr())
}