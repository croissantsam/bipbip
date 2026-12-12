//! Navigation, history and input: loading a document, walking the history
//! stack, and the hit tests that turn a viewport point into a link.
//!
//! Split out of `lib.rs` so that file stays under the size limit
//! (`AGENTS.md` rule 6). The behaviour is the one that lived there.

use std::ffi::{c_char, CStr};
use std::ptr;

use crate::backend::Backend;
use crate::{
    err, ok, on_owner_thread, wrong_thread, Source, SFEngine, SFPage, SFStatus,
    SF_ERR_INVALID_ARG, SF_ERR_INVALID_HANDLE, SF_ERR_INVALID_UTF8, SF_ERR_IO, SF_ERR_UNIMPLEMENTED,
};

/// Navigate to a URL. M1 supports `file://` URLs to local HTML fixtures.
/// Other schemes report unimplemented.
#[no_mangle]
pub extern "C" fn sf_page_load_url(
    engine: *mut SFEngine,
    page: *mut SFPage,
    utf8_url: *const c_char,
) -> SFStatus {
    if !engine.is_null() && !on_owner_thread(unsafe { (*engine).owner }) {
        return wrong_thread("sf_page_load_url");
    }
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
    if !on_owner_thread(unsafe { (*engine).owner }) || !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_load_url");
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

    let status = if let Some(path) = url.strip_prefix("file://") {
        load_file(page, path)
    } else if url.starts_with("http://") || url.starts_with("https://") {
        load_http(page, url, referrer_policy)
    } else {
        return err(
            SF_ERR_UNIMPLEMENTED,
            "only file://, http:// and https:// URLs are supported",
        );
    };
    // A page's script may have asked for a device while it loaded.
    page.pump_permission_prompts();
    status
}

/// Navigate to an HTTP(S) URL, loading subresources, then render.
pub(crate) fn load_http(
    page: &mut SFPage,
    url: &str,
    referrer_policy: Option<swiftforge_net::ReferrerPolicy>,
) -> SFStatus {
    if let Some(failure) = &page.failure {
        return err(SF_ERR_IO, failure);
    }
    // A renderer process runs its document in another process, and stepping
    // that load over the wire is ADR 0054 step 3: until it lands, the remote arm
    // keeps the one blocking call.
    if Backend::for_load(&mut page.backend, &page.service_workers).is_remote() {
        let prefers_dark = page.prefers_dark;
        let result = Backend::for_load(&mut page.backend, &page.service_workers).load_url(
            url,
            referrer_policy,
            prefers_dark,
        );
        return match result {
            Ok(()) => {
                page.source = Some(Source::Url(url.to_string()));
                page.commit_history(url);
                page.share_history();
                ok()
            }
            Err(e) => err(SF_ERR_IO, &e),
        };
    }
    // One load path: the blocking call is the stepper with no budget.
    if let Err(status) = crate::load::begin(page, url, referrer_policy) {
        // A load that cannot be stepped (an unsupported scheme) falls back to
        // the scheme's own path only where one exists; http(s) always can.
        return status;
    }
    crate::load::pump(page, std::time::Duration::ZERO)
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_load_file");
    }
    let path = match unsafe { CStr::from_ptr(utf8_path) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(SF_ERR_INVALID_UTF8, "path not utf-8"),
    };
    let page = unsafe { &mut *page };
    let status = load_file(page, path);
    page.pump_permission_prompts();
    status
}

pub(crate) fn load_file(page: &mut SFPage, path: &str) -> SFStatus {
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
    let prefers_dark = page.prefers_dark;
    let result = Backend::for_load(&mut page.backend, &page.service_workers).load_document(
        &url,
        &html,
        prefers_dark,
        &page.service_workers,
    );
    match result {
        Ok(()) => {
            page.source = Some(Source::Html(html));
            page.commit_history(&url);
            page.share_history();
            ok()
        }
        Err(e) => err(SF_ERR_IO, &e),
    }
}

/// Whether this page renders in a separate process (ADR 0010). Lets the shell
/// show which engine is running, and lets tests prove the split happened.
#[no_mangle]
pub extern "C" fn sf_page_is_remote(page: *mut SFPage) -> bool {
    if page.is_null() {
        return false;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_is_remote");
        return false;
    }
    unsafe { &*page }
        .backend
        .as_ref()
        .is_some_and(|backend| backend.is_remote())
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
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_set_frame_isolation");
    }
    let page = unsafe { &mut *page };
    let Some(backend) = page.backend.as_mut() else {
        return err(SF_ERR_UNIMPLEMENTED, "frame isolation needs the out-of-process renderer");
    };
    if backend.set_frame_isolation(enabled) {
        ok()
    } else {
        err(SF_ERR_UNIMPLEMENTED, "frame isolation needs the out-of-process renderer")
    }
}

/// How many cross-site frames this page composites from their own renderer
/// processes (0 when it renders in-process or has no such frame).
#[no_mangle]
pub extern "C" fn sf_page_child_frames(page: *mut SFPage) -> usize {
    if page.is_null() {
        return 0;
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        wrong_thread("sf_page_child_frames");
        return 0;
    }
    unsafe { &*page }
        .backend
        .as_ref()
        .map_or(0, |backend| backend.child_frame_count())
}

