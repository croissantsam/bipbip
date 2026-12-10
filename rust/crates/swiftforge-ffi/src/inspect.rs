//! What a page exposes to assistive tools and to the shell's find bar: its
//! accessibility tree, and the matches of a find query, both as JSON.
//!
//! The engine builds both from the document the page is showing and the layout
//! it measured, so a box `display: none` removed is in neither. The C calls only
//! hand strings across; the shape lives in the engine
//! (`swiftforge_page::a11y::AccessibilityTree::to_json`,
//! `swiftforge_product::find::Find::to_json`), so there is one implementation
//! and one test per shape.
//!
//! Both calls work for a page in a renderer process as well as in process: the
//! tree and the search are computed where the document is, and only the JSON
//! crosses the protocol (`QueryKind::AccessibilityJson`, `QueryKind::FindJson`).
//! A page with no document loaded is `SF_ERR_INVALID_HANDLE`, not an empty
//! answer: "no page" and "a page with nothing exposed" are different facts.
//!
//! The caller owns the returned string and frees it with `sf_string_free`.

use std::ffi::{c_char, CStr, CString};
use std::ptr;

use swiftforge_page::a11y::AccessibilityTree;
use swiftforge_product::find::Find;

use crate::{
    err, ok, on_owner_thread, wrong_thread, SFPage, SFStatus, SF_ERR_INTERNAL,
    SF_ERR_INVALID_HANDLE, SF_ERR_INVALID_UTF8, SF_ERR_IO,
};

/// Write `json` into `*out_json` for the caller to free with `sf_string_free`.
fn hand_over(json: String, out_json: *mut *mut c_char, what: &str) -> SFStatus {
    match CString::new(json) {
        Ok(text) => {
            unsafe { *out_json = text.into_raw() };
            ok()
        }
        // A NUL inside the JSON would cut the string short at the boundary, so
        // it is a failure rather than a truncated tree.
        Err(_) => err(SF_ERR_INTERNAL, &format!("{what} holds a NUL byte")),
    }
}

/// The accessibility tree as JSON: `role`, `name`, `value`, `level`, `frame`,
/// `exactFrame`, `states`, `live` and `children`, one object per exposed node.
///
/// `*out_json` is set to a string the caller frees with `sf_string_free`; it is
/// set to null on failure.
#[no_mangle]
pub extern "C" fn sf_page_accessibility_json(
    page: *mut SFPage,
    out_json: *mut *mut c_char,
) -> SFStatus {
    if page.is_null() || out_json.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page or out_json");
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_accessibility_json");
    }
    unsafe { *out_json = ptr::null_mut() };
    let page = unsafe { &mut *page };
    let json = if let Some(renderer) = &mut page.remote {
        match renderer.accessibility_json() {
            Ok(json) => json,
            Err(e) => return err(SF_ERR_IO, &e),
        }
    } else if let Some(in_process) = &page.page {
        AccessibilityTree::of(in_process).to_json()
    } else {
        return err(SF_ERR_INVALID_HANDLE, "no page loaded");
    };
    hand_over(json, out_json, "the accessibility tree")
}

/// Every match of `query` in the text the page paints, as JSON:
/// `{"query":…,"index":0,"matches":[{"rect":{"x":…,"y":…,"width":…,"height":…},"text":…}]}`.
///
/// `index` is the current match, the one a find bar highlights most strongly.
/// The rects are in the page's own coordinates, which are the shell's: a match
/// is where the glyphs are, not where the DOM node is.
///
/// `*out_json` is set to a string the caller frees with `sf_string_free`; it is
/// set to null on failure.
#[no_mangle]
pub extern "C" fn sf_page_find_json(
    page: *mut SFPage,
    utf8_query: *const c_char,
    out_json: *mut *mut c_char,
) -> SFStatus {
    if page.is_null() || utf8_query.is_null() || out_json.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page, query or out_json");
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_find_json");
    }
    unsafe { *out_json = ptr::null_mut() };
    let query = match unsafe { CStr::from_ptr(utf8_query) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(SF_ERR_INVALID_UTF8, "query not utf-8"),
    };
    let page = unsafe { &mut *page };
    let json = if let Some(renderer) = &mut page.remote {
        match renderer.find_json(query) {
            Ok(json) => json,
            Err(e) => return err(SF_ERR_IO, &e),
        }
    } else if let Some(in_process) = &page.page {
        Find::of(in_process, query).to_json()
    } else {
        return err(SF_ERR_INVALID_HANDLE, "no page loaded");
    };
    hand_over(json, out_json, "the find result")
}
