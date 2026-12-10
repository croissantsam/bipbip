//! Saving a URL to a file, with progress, across the C ABI.
//!
//! The download is a stream copied to disk as it arrives
//! (`swiftforge_net::UreqFetcher::download`), not a body held in memory: a large
//! file costs a buffer, and the shell can show how far it has got.
//!
//! Two limits are stated rather than hidden. The request is a plain `GET`: it
//! carries no cookie jar and no `Referer`, because the FFI's transport has
//! neither yet, so a site that needs a session will answer with its sign-in
//! page — the shell must not treat that as the file. And a partial file is
//! removed on failure (`swiftforge_net` does it), so a failed download never
//! leaves something that looks complete.

use std::ffi::{c_char, c_void, CStr};
use std::path::Path;

use crate::{
    err, ok, on_owner_thread, set_error, wrong_thread, SFPage, SFStatus, SF_ERR_INVALID_HANDLE,
    SF_ERR_INVALID_UTF8, SF_ERR_IO,
};

/// Called with the running total after every chunk arrives.
pub type SFDownloadCallback = extern "C" fn(
    user_data: *mut c_void,
    page: *mut SFPage,
    bytes_received: u64,
);

/// Stream `utf8_url` into the file at `utf8_dest`.
///
/// `on_progress` may be null, and `user_data` is passed back untouched. `page`
/// is only carried to the callback, so the shell can name the tab that started
/// the download. `out_bytes` (may be null) receives the number of bytes written.
///
/// Answers `SF_ERR_IO` when the URL cannot be fetched or the file cannot be
/// written; the reason is in `sf_engine_last_error`.
#[no_mangle]
pub extern "C" fn sf_page_download(
    page: *mut SFPage,
    utf8_url: *const c_char,
    utf8_dest: *const c_char,
    on_progress: Option<
        extern "C" fn(*mut c_void, *mut SFPage, u64),
    >,
    user_data: *mut c_void,
    out_bytes: *mut u64,
) -> SFStatus {
    if page.is_null() || utf8_url.is_null() || utf8_dest.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page, url or destination");
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_download");
    }
    let url = match unsafe { CStr::from_ptr(utf8_url) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(SF_ERR_INVALID_UTF8, "url not utf-8"),
    };
    let dest = match unsafe { CStr::from_ptr(utf8_dest) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(SF_ERR_INVALID_UTF8, "destination not utf-8"),
    };
    if dest.is_empty() {
        return err(SF_ERR_INVALID_HANDLE, "empty destination path");
    }
    let fetcher = swiftforge_net::UreqFetcher::new();
    let result = fetcher.download(url, Path::new(dest), |received| {
        if let Some(callback) = on_progress {
            callback(user_data, page, received);
        }
    });
    match result {
        Ok(report) => {
            if !out_bytes.is_null() {
                unsafe { *out_bytes = report.bytes };
            }
            set_error("");
            ok()
        }
        Err(e) => err(SF_ERR_IO, &e.to_string()),
    }
}
