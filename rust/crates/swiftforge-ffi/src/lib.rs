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
use swiftforge_ipc::LinkInfo;
use swiftforge_page::{InteractivePage, Viewport};

mod remote;
use remote::RemotePage;

/// One bookmark the engine remembers: the title the page had when it was
/// added, its URL, and the id the shell names it by. Ids are assigned once and
/// never reused, so a shell that keeps one after a removal cannot hit a
/// different bookmark later.
#[derive(Clone, Debug)]
struct Bookmark {
    id: u64,
    title: String,
    url: String,
}

/// Opaque engine handle.
pub struct SFEngine {
    browser: Browser,
    /// In-memory bookmarks, in the order they were added.
    bookmarks: Vec<Bookmark>,
    /// The id the next bookmark gets; monotonic, never reused.
    next_bookmark_id: u64,
    /// Whether this engine may honor the in-process test escape. Development
    /// and test shells set it; a production binary leaves it false.
    allow_in_process: bool,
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
        bookmarks: Vec::new(),
        next_bookmark_id: 1,
        allow_in_process: false,
    }))
}

/// Allow this engine to honor `SF_RENDERER=in-process`. It defaults to false;
/// only a debug/test shell calls this, so a production engine always requires
/// a renderer. This is additive: it does not change `SFEngineConfig`'s layout.
#[no_mangle]
pub extern "C" fn sf_engine_set_in_process_allowed(engine: *mut SFEngine, allowed: bool) {
    if let Some(engine) = unsafe { engine.as_mut() } {
        engine.allow_in_process = allowed;
    }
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

/// Whether the in-process engine was explicitly requested by a test or
/// development shell. Production never enables `allow_in_process`, so the
/// environment variable is ignored there and a renderer is still required.
fn in_process_requested(engine: &SFEngine) -> bool {
    engine.allow_in_process
        && std::env::var("SF_RENDERER")
            .map(|flag| matches!(flag.to_ascii_lowercase().as_str(), "in-process" | "test"))
            .unwrap_or(false)
}

#[no_mangle]
pub extern "C" fn sf_page_create(engine: *mut SFEngine) -> *mut SFPage {
    if engine.is_null() {
        set_error("null engine");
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
    let key = match unsafe { CStr::from_ptr(utf8_key) }.to_str() {
        Ok(s) => s,
        Err(_) => return false,
    };
    let page = unsafe { &mut *page };
    if let Some(renderer) = &mut page.remote {
        return renderer.key(key);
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
    let page = unsafe { &mut *page };
    if let Some(renderer) = &mut page.remote {
        renderer.render();
        return;
    }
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
    let page = unsafe { &mut *page };
    if let Some(renderer) = &mut page.remote {
        return renderer.content_height();
    }
    page.page.as_ref().map(|p| p.content_height()).unwrap_or(0.0)
}

/// Navigate to a URL. M1 supports `file://` URLs to local HTML fixtures.
/// Other schemes report unimplemented.
#[no_mangle]
pub extern "C" fn sf_page_load_url(
    engine: *mut SFEngine,
    page: *mut SFPage,
    utf8_url: *const c_char,
) -> SFStatus {
    sf_page_load_url_with_referrer_policy(engine, page, utf8_url, ptr::null())
}

/// Navigate to a URL under the referrer policy its navigation named (the
/// `referrer_policy` of `sf_page_click_navigation`). A null or empty policy
/// means the engine default. The policy governs the document request itself;
/// once committed, the new document's own `Referrer-Policy` takes over.
#[no_mangle]
pub extern "C" fn sf_page_load_url_with_referrer_policy(
    engine: *mut SFEngine,
    page: *mut SFPage,
    utf8_url: *const c_char,
    utf8_referrer_policy: *const c_char,
) -> SFStatus {
    if engine.is_null() || page.is_null() || utf8_url.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null engine, page, or url");
    }
    let url = match unsafe { CStr::from_ptr(utf8_url) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(SF_ERR_INVALID_UTF8, "url not utf-8"),
    };
    let referrer_policy = if utf8_referrer_policy.is_null() {
        None
    } else {
        let token = match unsafe { CStr::from_ptr(utf8_referrer_policy) }.to_str() {
            Ok(s) => s,
            Err(_) => return err(SF_ERR_INVALID_UTF8, "referrer policy not utf-8"),
        };
        if token.is_empty() {
            None
        } else {
            match swiftforge_net::ReferrerPolicy::parse(token) {
                Some(policy) => Some(policy),
                None => {
                    return err(
                        SF_ERR_INVALID_ARG,
                        &format!("unknown referrer policy: {token}"),
                    )
                }
            }
        }
    };
    let page = unsafe { &mut *page };
    if let Some(failure) = &page.failure {
        return err(SF_ERR_IO, failure);
    }

    if let Some(path) = url.strip_prefix("file://") {
        return load_file(page, path);
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        return load_http(page, url, referrer_policy);
    }
    err(
        SF_ERR_UNIMPLEMENTED,
        "only file://, http:// and https:// URLs are supported",
    )
}

/// Navigate to an HTTP(S) URL, loading subresources, then render.
fn load_http(
    page: &mut SFPage,
    url: &str,
    referrer_policy: Option<swiftforge_net::ReferrerPolicy>,
) -> SFStatus {
    if let Some(failure) = &page.failure {
        return err(SF_ERR_IO, failure);
    }
    if let Some(renderer) = &mut page.remote {
        return match renderer.load_url_with_referrer_policy(url, referrer_policy) {
            Ok(()) => {
                page.source = Some(Source::Url(url.to_string()));
                page.commit_history(url);
                ok()
            }
            Err(e) => err(SF_ERR_IO, &e),
        };
    }
    // The document viewport is in CSS pixels, while the canvas is in device
    // pixels (see `sf_page_set_viewport`), so the canvas cannot size it.
    let vp = page
        .page
        .as_ref()
        .map(|p| p.viewport())
        .unwrap_or(Viewport {
            width: 1280.0,
            height: 800.0,
        });
    // In process the document is fetched by a transport with no identity: it
    // carries no `Referer` at all, so a navigation's policy has nothing to
    // suppress here. Only the out-of-process browser has a document to refer to.
    let _ = referrer_policy;
    // A new document keeps the display's pixel ratio: it is rasterized at the
    // same resolution as the one it replaces.
    let scale = page.page.as_ref().map(|p| p.device_scale()).unwrap_or(1.0);
    let fetcher = swiftforge_net::UreqFetcher::new();
    match swiftforge_page::navigate(&fetcher, url, vp) {
        Ok((mut ip, report)) => {
            if let Some(first) = report.failed.into_iter().next() {
                set_error(&format!("subresource error: {first}"));
            }
            ip.set_device_scale(scale);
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
    if let Some(failure) = &page.failure {
        return err(SF_ERR_IO, failure);
    }
    let html = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => return err(SF_ERR_IO, &format!("cannot read {path}: {e}")),
    };
    // History keeps URLs, so an entry the embedder reads back is one it can show
    // as it stands.
    let url = format!("file://{path}");
    if let Some(renderer) = &mut page.remote {
        return match renderer.load(&url, html.as_bytes()) {
            Ok(()) => {
                page.source = Some(Source::Html(html));
                page.commit_history(&url);
                ok()
            }
            Err(e) => err(SF_ERR_IO, &e),
        };
    }
    // The document viewport is in CSS pixels, while the canvas is in device
    // pixels (see `sf_page_set_viewport`), so the canvas cannot size it.
    let vp = page
        .page
        .as_ref()
        .map(|p| p.viewport())
        .unwrap_or(Viewport {
            width: 1280.0,
            height: 800.0,
        });
    let scale = page.page.as_ref().map(|p| p.device_scale()).unwrap_or(1.0);
    let mut ip = InteractivePage::new(&html, vp);
    ip.set_device_scale(scale);
    // Execute inline scripts, then render.
    let errors = ip.run_inline_scripts();
    if let Some(first) = errors.into_iter().next() {
        set_error(&format!("script error: {first}"));
    }
    ip.render();
    page.page = Some(ip);
    page.source = Some(Source::Html(html));
    page.commit_history(&url);
    ok()
}

/// Whether this page renders in a separate process (ADR 0010). Lets the shell
/// show which engine is running, and lets tests prove the split happened.
#[no_mangle]
pub extern "C" fn sf_page_is_remote(page: *mut SFPage) -> bool {
    if page.is_null() {
        return false;
    }
    unsafe { &*page }.remote.is_some()
}

/// Turn out-of-process cross-site frames on (ADR 0010). Applies to documents
/// loaded after the call.
///
/// Only a page that renders in its own process can isolate its frames: the
/// in-process engine reports `SF_ERR_UNIMPLEMENTED` and keeps rendering frames
/// itself, exactly as before.
#[no_mangle]
pub extern "C" fn sf_page_set_frame_isolation(page: *mut SFPage, enabled: bool) -> SFStatus {
    if page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page");
    }
    let page = unsafe { &mut *page };
    match &mut page.remote {
        Some(renderer) => {
            renderer.set_frame_isolation(enabled);
            ok()
        }
        None => err(
            SF_ERR_UNIMPLEMENTED,
            "frame isolation needs the out-of-process renderer",
        ),
    }
}

/// How many cross-site frames this page composites from their own renderer
/// processes (0 when it renders in-process or has no such frame).
#[no_mangle]
pub extern "C" fn sf_page_child_frames(page: *mut SFPage) -> usize {
    if page.is_null() {
        return 0;
    }
    unsafe { &*page }
        .remote
        .as_ref()
        .map_or(0, |renderer| renderer.child_frame_count())
}

/// The width of the rendered surface in pixels, or 0 if nothing rendered.
#[no_mangle]
pub extern "C" fn sf_page_width(page: *mut SFPage) -> u32 {
    if page.is_null() {
        return 0;
    }
    let page = unsafe { &*page };
    if let Some(renderer) = &page.remote {
        return renderer.pixels().map(|(_, w, _)| w).unwrap_or(0);
    }
    page.page
        .as_ref()
        .and_then(|p| p.canvas().map(|c| c.width as u32))
        .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn sf_page_height(page: *mut SFPage) -> u32 {
    if page.is_null() {
        return 0;
    }
    let page = unsafe { &*page };
    if let Some(renderer) = &page.remote {
        return renderer.pixels().map(|(_, _, h)| h).unwrap_or(0);
    }
    page.page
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
    if let Some(renderer) = &page.remote {
        let Some((pixels, _, _)) = renderer.pixels() else {
            return 0;
        };
        let n = pixels.len().min(out_len);
        unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), out, n) };
        return n;
    }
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
    let page = unsafe { &mut *page };
    if let Some(renderer) = &mut page.remote {
        return renderer.node_count();
    }
    page.page.as_ref().map(|p| p.node_count()).unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn sf_page_display_items(page: *mut SFPage) -> usize {
    if page.is_null() {
        return 0;
    }
    let page = unsafe { &mut *page };
    if let Some(renderer) = &mut page.remote {
        return renderer.display_items();
    }
    page.page.as_ref().map(|p| p.display_items()).unwrap_or(0)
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

/// Load a history entry without touching history. History navigation replays an
/// entry, so no link named a policy for it.
fn load_target(page: &mut SFPage, target: &str) -> SFStatus {
    if let Some(path) = target.strip_prefix("file://") {
        load_file(page, path)
    } else if target.starts_with("http://") || target.starts_with("https://") {
        load_http(page, target, None)
    } else {
        err(
            SF_ERR_UNIMPLEMENTED,
            &format!("unsupported history entry: {target}"),
        )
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
    if page.is_null() {
        return 0;
    }
    unsafe { &*page }.history.len()
}

/// The URL of the history entry the page is showing (a `file:` entry included).
/// History navigation loads an entry without committing a new one, so this is
/// how the embedder learns where the page actually went. The pointer is a thread-local buffer valid
/// until the next FFI call; do not free it. Null for a null page or an empty
/// history.
#[no_mangle]
pub extern "C" fn sf_page_current_url(page: *mut SFPage) -> *const c_char {
    if page.is_null() {
        return ptr::null();
    }
    let entry = {
        let page = unsafe { &*page };
        page.history.get(page.history_pos).cloned()
    };
    borrowed_c_string(entry)
}

/// A string handed to the caller for the length of this call only: the buffer
/// lives in a thread-local, so the embedder must copy what it needs before the
/// next FFI call.
fn borrowed_c_string(text: Option<String>) -> *const c_char {
    thread_local! {
        static BUF: std::cell::RefCell<Option<CString>> = const { std::cell::RefCell::new(None) };
    }
    BUF.with(|slot| {
        *slot.borrow_mut() = text.and_then(|text| CString::new(text).ok());
        slot.borrow()
            .as_ref()
            .map(|s| s.as_ptr())
            .unwrap_or(ptr::null())
    })
}

/// Why the renderer was killed, while its crash page is showing: the browser's
/// own reason (a limit, a crash, a hang), not a generic message. Borrowed until
/// the next FFI call; null for a null page, a local page, or no crash.
#[no_mangle]
pub extern "C" fn sf_page_crash_reason(page: *mut SFPage) -> *const c_char {
    if page.is_null() {
        return ptr::null();
    }
    let reason = {
        let page = unsafe { &*page };
        page.remote
            .as_ref()
            .and_then(|remote| remote.crash_reason())
            .map(str::to_string)
    };
    borrowed_c_string(reason)
}

/// A cheap liveness check for an idle page: one non-blocking pass over the
/// renderer's pipe, with no wait, no layout and no frame.
///
/// Loading, clicking, scrolling and querying already pump the renderer, so they
/// notice a death by themselves. A tab nobody is touching does none of those,
/// and without this check a renderer that died while the user was reading
/// stayed dead on screen until the next click or reload. The shell calls this
/// on a timer; `true` means there is news (a death, a crossed limit, the crash
/// page painting), so it only re-reads the status line when the answer changed.
/// A page that renders in-process has no renderer to watch and always answers
/// false.
#[no_mangle]
pub extern "C" fn sf_page_poll_idle(page: *mut SFPage) -> bool {
    if page.is_null() {
        return false;
    }
    let page = unsafe { &mut *page };
    match &mut page.remote {
        Some(renderer) => renderer.poll_idle(),
        None => false,
    }
}

/// The renderer process this page lives in, or 0 when it has none: a local
/// page runs in the shell itself, so there is no child process to name — and
/// nothing to signal.
#[no_mangle]
pub extern "C" fn sf_page_renderer_pid(page: *mut SFPage) -> u32 {
    if page.is_null() {
        return 0;
    }
    unsafe { &*page }
        .remote
        .as_ref()
        .map_or(0, |renderer| renderer.pid())
}

/// Reload the current history entry.
///
/// A reload replaces the document in place: the entry is fetched again (or the
/// file re-read) and the history is left exactly as it was, so the back/forward
/// stack does not grow and the reloaded page is still the current entry.
#[no_mangle]
pub extern "C" fn sf_page_reload(page: *mut SFPage) -> SFStatus {
    if page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page");
    }
    let page = unsafe { &mut *page };
    let Some(target) = page.history.get(page.history_pos).cloned() else {
        return err(SF_ERR_INVALID_ARG, "nothing to reload");
    };
    // Loading commits a history entry; a reload must not. Restore the stack
    // either way, so a failed reload does not leave a phantom entry behind.
    let saved = (page.history.clone(), page.history_pos);
    let st = load_target(page, &target);
    page.history = saved.0;
    page.history_pos = saved.1;
    st
}

/// Add a bookmark (title, url). Returns the new count.
///
/// The engine assigns the bookmark a stable id; the shell learns it from
/// [`sf_engine_bookmarks_json`]. This signature is the original one and keeps
/// working: a caller that only counts bookmarks needs nothing else.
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
    let id = engine.next_bookmark_id;
    engine.next_bookmark_id += 1;
    engine.bookmarks.push(Bookmark { id, title, url });
    engine.bookmarks.len()
}

#[no_mangle]
pub extern "C" fn sf_engine_bookmark_count(engine: *mut SFEngine) -> usize {
    if engine.is_null() { return 0; }
    unsafe { &*engine }.bookmarks.len()
}

/// The engine's bookmarks as JSON, in the order they were added:
/// `[{"id":1,"title":"…","url":"…"}]`. The pointer is a thread-local buffer
/// valid until the next FFI call; do not free it. Returns null for a null
/// engine.
#[no_mangle]
pub extern "C" fn sf_engine_bookmarks_json(engine: *mut SFEngine) -> *const c_char {
    thread_local! {
        static BUF: RefCell<Option<CString>> = const { RefCell::new(None) };
    }
    if engine.is_null() {
        return ptr::null();
    }
    let engine = unsafe { &*engine };
    let mut json = String::from("[");
    for (i, b) in engine.bookmarks.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            "{{\"id\":{},\"title\":\"{}\",\"url\":\"{}\"}}",
            b.id,
            json_escape(&b.title),
            json_escape(&b.url)
        ));
    }
    json.push(']');
    BUF.with(|slot| {
        *slot.borrow_mut() = CString::new(json).ok();
        slot.borrow()
            .as_ref()
            .map(|s| s.as_ptr())
            .unwrap_or(ptr::null())
    })
}

/// Remove the bookmark whose id is `id`. Removing one that is not there is an
/// error, not a silent success: the caller's list is out of date.
#[no_mangle]
pub extern "C" fn sf_engine_remove_bookmark(engine: *mut SFEngine, id: u64) -> SFStatus {
    if engine.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null engine");
    }
    let engine = unsafe { &mut *engine };
    let before = engine.bookmarks.len();
    engine.bookmarks.retain(|b| b.id != id);
    if engine.bookmarks.len() == before {
        return err(SF_ERR_INVALID_ARG, "no bookmark with that id");
    }
    ok()
}

/// JSON string body escaping for [`sf_engine_bookmarks_json`]: the characters
/// JSON requires escaped, plus the control range as `\u00XX`.
fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[no_mangle]
pub extern "C" fn sf_engine_page_count(engine: *mut SFEngine) -> usize {
    if engine.is_null() {
        return 0;
    }
    unsafe { &*engine }.browser.page_count()
}

/// The document's title (empty when it has none), for a window caption. The
/// returned pointer is a thread-local buffer valid until the next FFI call; do
/// not free it. Returns null only for a null page.
#[no_mangle]
pub extern "C" fn sf_page_title(page: *mut SFPage) -> *const c_char {
    thread_local! {
        static BUF: std::cell::RefCell<Option<CString>> = const { std::cell::RefCell::new(None) };
    }
    if page.is_null() {
        return ptr::null();
    }
    let title = {
        let page = unsafe { &mut *page };
        match &mut page.remote {
            Some(renderer) => renderer.eval_string("document.title").unwrap_or_default(),
            None => page
                .page
                .as_ref()
                .map(|p| p.dom().borrow().title())
                .unwrap_or_default(),
        }
    };
    BUF.with(|slot| {
        *slot.borrow_mut() = CString::new(title).ok();
        slot.borrow()
            .as_ref()
            .map(|s| s.as_ptr())
            .unwrap_or(ptr::null())
    })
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
    let json = {
        let page = unsafe { &*page };
        match &page.remote {
            Some(renderer) => match renderer.text_runs_json() {
                Some(json) => json,
                None => return ptr::null(),
            },
            None => match &page.page {
                Some(p) => p.text_runs_json(),
                None => return ptr::null(),
            },
        }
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
    if let Some(renderer) = &mut page.remote {
        renderer.dispatch(node_id, ty);
        return ok();
    }
    if let Some(ip) = &mut page.page {
        ip.dispatch(node_id, ty);
        ip.render();
    }
    ok()
}

/// Hit-test a viewport point (CSS px) and follow links: dispatches a `click`
/// on the element under the point and returns the resolved URL of the nearest
/// `<a href>` as a UTF-8 string, or null when the click was not on a link.
///
/// The policy the link named is dropped here: use
/// `sf_page_click_navigation` to carry it with the URL.
#[no_mangle]
pub extern "C" fn sf_page_click(page: *mut SFPage, x: f32, y: f32) -> *const c_char {
    let mut navigation = SFNavigation {
        url: ptr::null(),
        referrer_policy: ptr::null(),
        target: ptr::null(),
    };
    if !sf_page_click_navigation(page, x, y, &mut navigation) {
        return ptr::null();
    }
    navigation.url
}

/// Shared body of the two click queries: `new_tab` resolves the link without
/// following it.
fn click_into(
    page: *mut SFPage,
    x: f32,
    y: f32,
    new_tab: bool,
    out: *mut SFNavigation,
) -> bool {
    thread_local! {
        static URL: std::cell::RefCell<Option<CString>> = const { std::cell::RefCell::new(None) };
        static POLICY: std::cell::RefCell<Option<CString>> =
            const { std::cell::RefCell::new(None) };
        static TARGET: std::cell::RefCell<Option<CString>> =
            const { std::cell::RefCell::new(None) };
    }
    if out.is_null() || page.is_null() || !x.is_finite() || !y.is_finite() {
        return false;
    }
    let page = unsafe { &mut *page };
    let found = if let Some(renderer) = &mut page.remote {
        if new_tab {
            renderer.click_in_new_tab(x, y)
        } else {
            renderer.click(x, y)
        }
    } else if let Some(ip) = &mut page.page {
        if new_tab {
            ip.link_at(x, y)
                .map(|link| LinkInfo::new(link.url, link.no_referrer, link.target))
        } else {
            let before = ip.dom_signature();
            let url = ip.click_at(x, y);
            // Only pay for a full re-render when a click handler actually
            // changed the document; clicks on static content need no repaint.
            if ip.dom_signature() != before {
                ip.render();
            }
            let no_referrer = ip.take_link_noreferrer();
            let link_target = ip.take_link_target();
            url.map(|url| LinkInfo::new(url, no_referrer, link_target))
        }
    } else {
        None
    };
    let Some(link) = found else {
        return false;
    };
    let navigation = unsafe { &mut *out };
    navigation.url = URL.with(|b| {
        *b.borrow_mut() = CString::new(link.url).ok();
        b.borrow().as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null())
    });
    navigation.referrer_policy = POLICY.with(|b| {
        *b.borrow_mut() = link
            .referrer_policy
            .and_then(|policy| CString::new(policy).ok());
        b.borrow().as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null())
    });
    navigation.target = TARGET.with(|b| {
        *b.borrow_mut() = link.target.and_then(|t| CString::new(t).ok());
        b.borrow().as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null())
    });
    true
}

/// Hit-test a viewport point (CSS px) and follow links, reporting the whole
/// navigation the embedder must perform: the resolved URL, the referrer policy
/// the link named (`no-referrer` for `rel="noreferrer"`) and its `target`, if
/// any. Returns false when the point is not on a link.
#[no_mangle]
pub extern "C" fn sf_page_click_navigation(
    page: *mut SFPage,
    x: f32,
    y: f32,
    out: *mut SFNavigation,
) -> bool {
    click_into(page, x, y, false, out)
}

/// The link a click with new-tab intent (⌘-click, middle click) would open at a
/// viewport point, without following it — including inside an isolated frame, so
/// the shell opens a tab and the frame keeps its document. Returns false when
/// the point is not on a link.
#[no_mangle]
pub extern "C" fn sf_page_click_new_tab(
    page: *mut SFPage,
    x: f32,
    y: f32,
    out: *mut SFNavigation,
) -> bool {
    click_into(page, x, y, true, out)
}

/// Move the pointer to a viewport point (CSS px): `:hover` follows it and the
/// page repaints when that changed; `out` (when not null) receives the link now
/// under it. One call per move, in process or across the renderer split alike.
/// Returns whether the page changed.
#[no_mangle]
pub extern "C" fn sf_page_pointer(
    page: *mut SFPage,
    x: f32,
    y: f32,
    out: *mut SFNavigation,
) -> bool {
    thread_local! {
        static URL: std::cell::RefCell<Option<CString>> = const { std::cell::RefCell::new(None) };
        static POLICY: std::cell::RefCell<Option<CString>> =
            const { std::cell::RefCell::new(None) };
        static TARGET: std::cell::RefCell<Option<CString>> =
            const { std::cell::RefCell::new(None) };
    }
    if page.is_null() || !x.is_finite() || !y.is_finite() {
        return false;
    }
    let page = unsafe { &mut *page };
    let (changed, link) = if let Some(renderer) = &mut page.remote {
        let pointer = renderer.pointer(x, y);
        (pointer.changed, pointer.link)
    } else if let Some(ip) = &mut page.page {
        let changed = ip.set_hover_at(x, y);
        let link = ip
            .link_at(x, y)
            .map(|link| LinkInfo::new(link.url, link.no_referrer, link.target));
        (changed, link)
    } else {
        (false, None)
    };
    if out.is_null() {
        return changed;
    }
    let navigation = unsafe { &mut *out };
    navigation.url = URL.with(|b| {
        *b.borrow_mut() = link
            .as_ref()
            .and_then(|link| CString::new(link.url.clone()).ok());
        b.borrow().as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null())
    });
    navigation.referrer_policy = POLICY.with(|b| {
        *b.borrow_mut() = link
            .as_ref()
            .and_then(|link| link.referrer_policy.clone())
            .and_then(|policy| CString::new(policy).ok());
        b.borrow().as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null())
    });
    navigation.target = TARGET.with(|b| {
        *b.borrow_mut() = link
            .as_ref()
            .and_then(|link| link.target.clone())
            .and_then(|target| CString::new(target).ok());
        b.borrow().as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null())
    });
    changed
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
    if let Some(renderer) = &mut page.remote {
        return match renderer.eval(src) {
            Ok(()) => ok(),
            Err(e) => err(SF_ERR_INTERNAL, &e),
        };
    }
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
    if let Some(renderer) = &mut page.remote {
        return match renderer.eval_number(src) {
            Ok(n) => n,
            Err(e) => {
                set_error(&e);
                0.0
            }
        };
    }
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
    let out = if let Some(renderer) = &mut page.remote {
        match renderer.eval_string(src) {
            Ok(text) => text,
            Err(e) => {
                set_error(&e);
                String::new()
            }
        }
    } else if let Some(ip) = &mut page.page {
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