//! The permission prompts of one page, across the C ABI.
//!
//! A page's device request becomes a prompt for the shell, never a device
//! access of its own (ADR 0010): the renderer is sandboxed, and only the browser
//! can open a camera, read a position or touch the clipboard.
//!
//! The shell answers with [`sf_page_resolve_permission`]. One function carries
//! every answer: `payload` is the text of a granted clipboard read, or
//! `latitude,longitude,accuracy` for a granted position, and is unused otherwise.
//!
//! A notification the origin is already allowed to show is delivered through the
//! same handler with kind `notifications-shown` and request id 0: it needs no
//! answer, so the shell posts it and does not resolve it.

use std::ffi::{c_char, c_void, CStr, CString};

use swiftforge_page::permissions::{self, PermissionDecision, PermissionHost, PermissionRequest};

use crate::{
    err, ok, on_owner_thread, wrong_thread, SFPage, SFStatus, SF_ERR_INVALID_ARG,
    SF_ERR_INVALID_HANDLE, SF_ERR_UNIMPLEMENTED,
};

/// Why a granted notification is delivered: no prompt, no answer.
const NOTIFICATION_SHOWN: &str = "notifications-shown";

/// The kind of a delivered notification, for the shell's handler.
///
/// The prompt kinds are `geolocation`, `notifications`, `clipboard-read` and
/// `clipboard-write`.
pub type SFPermissionCallback = extern "C" fn(
    user_data: *mut c_void,
    page: *mut SFPage,
    request_id: u64,
    kind: *const c_char,
    origin: *const c_char,
    detail: *const c_char,
);

/// A [`PermissionHost`] that asks the shell through the C callback.
///
/// The shell always answers later: showing a prompt takes a user, so `ask`
/// returns `None` and the answer arrives on [`sf_page_resolve_permission`].
struct CallbackHost {
    handler: SFPermissionCallback,
    user_data: *mut c_void,
    page: *mut SFPage,
}

impl CallbackHost {
    fn call(&self, id: u64, kind: &str, origin: &str, detail: &str) {
        let kind = CString::new(kind).unwrap_or_default();
        let origin = CString::new(origin).unwrap_or_default();
        let detail = CString::new(detail).unwrap_or_default();
        (self.handler)(
            self.user_data,
            self.page,
            id,
            kind.as_ptr(),
            origin.as_ptr(),
            detail.as_ptr(),
        );
    }
}

impl PermissionHost for CallbackHost {
    fn ask(&self, request: &PermissionRequest) -> Option<PermissionDecision> {
        self.call(
            request.id,
            request.kind.as_str(),
            &request.origin,
            &request.detail,
        );
        None
    }

    fn deliver_notification(&self, title: &str, body: &str) {
        let detail = if body.is_empty() {
            title.to_string()
        } else {
            format!("{title}\n{body}")
        };
        self.call(0, NOTIFICATION_SHOWN, "", &detail);
    }
}

/// Register the shell's prompt callback for this page.
///
/// A null `handler` removes the prompt: requests then stay pending, which is the
/// engine's own answer to "nobody asked the user".
#[no_mangle]
pub extern "C" fn sf_page_set_permission_handler(
    page: *mut SFPage,
    // Spelled out rather than named: cbindgen writes a named `Option<fn>` as an
    // opaque struct, which no C or Swift caller can pass a function to.
    handler: Option<
        extern "C" fn(
            *mut c_void,
            *mut SFPage,
            u64,
            *const c_char,
            *const c_char,
            *const c_char,
        ),
    >,
    user_data: *mut c_void,
) -> SFStatus {
    if page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page");
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_set_permission_handler");
    }
    let page = unsafe { &mut *page };
    if page.remote.is_some() {
        // A renderer page asks its questions in its own process (ADR 0010). The
        // prompt crosses the protocol as a message, so this side only keeps the
        // callback and shows whatever the renderer already raised.
        page.permission_handler = handler.map(|handler| (handler, user_data));
        page.pump_permission_prompts();
        return ok();
    }
    page.permission_handler = None;
    let Some(in_process) = page.page.as_ref() else {
        return err(SF_ERR_UNIMPLEMENTED, "this page has no engine");
    };
    match handler {
        Some(handler) => permissions::set_host(
            in_process,
            std::rc::Rc::new(CallbackHost {
                handler,
                user_data,
                // The handler lives in this page's own state, so the pointer is
                // valid for as long as a prompt can name it.
                page: page as *const SFPage as *mut SFPage,
            }),
        ),
        None => permissions::clear_host(in_process),
    }
    ok()
}

/// Answer the prompt `request_id` for this page.
///
/// `granted == false` refuses: the page hears the refusal as the error its API
/// reports, and nothing it asked for is reached. `payload` may be null.
#[no_mangle]
pub extern "C" fn sf_page_resolve_permission(
    page: *mut SFPage,
    request_id: u64,
    granted: bool,
    payload: *const c_char,
) -> SFStatus {
    if page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page");
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_resolve_permission");
    }
    let page = unsafe { &mut *page };
    let payload = if payload.is_null() {
        None
    } else {
        match unsafe { CStr::from_ptr(payload) }.to_str() {
            Ok(text) => Some(text),
            Err(_) => return err(SF_ERR_INVALID_ARG, "payload not utf-8"),
        }
    };
    if let Some(renderer) = page.remote.as_mut() {
        // The answer is a message to the renderer, which settles the prompt on
        // its own page; the page's callbacks then run at its next task.
        return if renderer.answer_permission(request_id, granted, payload) {
            ok()
        } else {
            err(
                SF_ERR_INVALID_ARG,
                "no permission request with that id waits on this page",
            )
        };
    }
    let Some(in_process) = page.page.as_ref() else {
        return err(SF_ERR_UNIMPLEMENTED, "this page has no engine");
    };
    if permissions::resolve_host_answer(in_process, request_id, granted, payload) {
        ok()
    } else {
        err(
            SF_ERR_INVALID_ARG,
            "no permission request with that id waits on this page",
        )
    }
}
