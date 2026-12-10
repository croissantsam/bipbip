//! What a page reports about itself: its pixels and size, its counters, its
//! history, its crash and idle state, its title and text runs, and the input
//! it accepts.
//!
//! Split out of `lib.rs` so that file stays under the 1000-line limit
//! (`AGENTS.md` rule 6). The behaviour is the one that lived there.

use std::ffi::{c_char, CStr, CString};
use std::ptr;

use swiftforge_ipc::LinkInfo;

use crate::navigation::{load_file, load_http};
use crate::{
    err, ok, on_owner_thread, set_error, wrong_thread, SFEngine, SFNavigation, SFPage, SFStatus,
    SF_ERR_INVALID_ARG, SF_ERR_INVALID_HANDLE, SF_ERR_INVALID_UTF8, SF_ERR_INTERNAL,
    SF_ERR_UNIMPLEMENTED,
};

/// The width of the rendered surface in pixels, or 0 if nothing rendered.
#[no_mangle]
pub extern "C" fn sf_page_width(page: *mut SFPage) -> u32 {
    if page.is_null() {
        return 0;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_width");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_height");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_copy_pixels");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_node_count");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_display_items");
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
    if !on_owner_thread(unsafe { (*engine).owner }) {
        return wrong_thread("sf_engine_poll_events");
    }
    ok()
}

impl SFPage {
    pub(crate) fn commit_history(&mut self, url: &str) {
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_go_back");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_go_forward");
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
pub(crate) fn load_target(page: &mut SFPage, target: &str) -> SFStatus {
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_can_go_back");
        return false;
    }
    unsafe { &*page }.history_pos > 0
}

#[no_mangle]
pub extern "C" fn sf_page_can_go_forward(page: *mut SFPage) -> bool {
    if page.is_null() { return false; }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_can_go_forward");
        return false;
    }
    let p = unsafe { &*page };
    p.history_pos + 1 < p.history.len()
}

#[no_mangle]
pub extern "C" fn sf_page_history_len(page: *mut SFPage) -> usize {
    if page.is_null() {
        return 0;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_history_len");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_current_url");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_crash_reason");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_poll_idle");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_renderer_pid");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_reload");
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

#[no_mangle]
pub extern "C" fn sf_engine_page_count(engine: *mut SFEngine) -> usize {
    if engine.is_null() {
        return 0;
    }
    if !on_owner_thread(unsafe { (*engine).owner }) {
        wrong_thread("sf_engine_page_count");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_title");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_text_runs_json");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_dispatch_event");
    }
    let ty = match unsafe { CStr::from_ptr(utf8_type) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(SF_ERR_INVALID_UTF8, "type not utf-8"),
    };
    let page = unsafe { &mut *page };
    if let Some(renderer) = &mut page.remote {
        renderer.dispatch(node_id, ty);
        // A handler that asks for a device must reach the shell now.
        page.pump_permission_prompts();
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
    if !page.is_null() && !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_click");
        return ptr::null();
    }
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_click");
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
    if !page.is_null() && !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_click_navigation");
        return false;
    }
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
    if !page.is_null() && !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_click_new_tab");
        return false;
    }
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_pointer");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_eval");
    }
    let src = match unsafe { CStr::from_ptr(utf8_src) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(SF_ERR_INVALID_UTF8, "source not utf-8"),
    };
    let page = unsafe { &mut *page };
    if let Some(renderer) = &mut page.remote {
        let status = match renderer.eval(src) {
            Ok(()) => ok(),
            Err(e) => err(SF_ERR_INTERNAL, &e),
        };
        page.pump_permission_prompts();
        return status;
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_eval_number");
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_eval_string");
        return ptr::null();
    }
    let src = match unsafe { CStr::from_ptr(utf8_src) }.to_str() {
        Ok(s) => s,
        Err(_) => return ptr::null(),
    };
    let page = unsafe { &mut *page };
    if page.remote.is_some() {
        // Run first, then hand any prompt the script raised to the shell, before
        // the answer string is copied out of the page.
        let out = match page.remote.as_mut() {
            Some(renderer) => match renderer.eval_string(src) {
                Ok(text) => text,
                Err(e) => {
                    set_error(&e);
                    String::new()
                }
            },
            None => String::new(),
        };
        page.pump_permission_prompts();
        return BUF.with(|b| {
            *b.borrow_mut() = CString::new(out).ok();
            b.borrow().as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null())
        });
    }
    // Only a page without a renderer reaches here: the remote path returned
    // above, after handing the shell any prompt the script raised.
    let out = match &mut page.page {
        Some(ip) => match ip.run_script(src) {
            Ok(v) => v.to_string(),
            Err(e) => { set_error(&e); String::new() }
        },
        None => String::new(),
    };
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
    if !on_owner_thread(unsafe { (*engine).owner }) || !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_state");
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