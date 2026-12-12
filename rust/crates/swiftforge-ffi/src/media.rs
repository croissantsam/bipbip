//! The media elements a page has, and the shell's control over them (ADR 0066).
//!
//! Phase 1 of ADR 0066: the shell learns which `<video>` elements exist, where
//! their boxes are, what URL they play and where their playhead is, then drives
//! their transport. The engine keeps the element and its state; the shell hands
//! the resolved URL to the platform player (phase 2), which is why the snapshot
//! carries the resolved URL and not the raw `src` attribute.
//!
//! Both calls work for a page in a renderer process as well as in process: the
//! snapshot is built where the document and its layout are, and only the JSON
//! and the answer cross the protocol (`QueryKind::MediaJson`,
//! `QueryKind::MediaCommand`). A page with no document is
//! `SF_ERR_INVALID_HANDLE`, not an empty list: "no page" and "a page with no
//! media" are different facts.
//!
//! The caller owns the returned string and frees it with `sf_string_free`.

use std::ffi::{c_char, CStr};
use std::ptr;

use crate::inspect::hand_over;
use crate::{
    err, ok, on_owner_thread, wrong_thread, SFPage, SFStatus, SF_ERR_INVALID_HANDLE,
    SF_ERR_INVALID_UTF8, SF_ERR_IO,
};

/// Every `<video>` and `<audio>` of the page, as JSON:
/// `{"elements":[{"node":…,"tag":…,"url":…,"rect":{"x":…,"y":…,"width":…,"height":…},"paused":…,"time":…,"duration":…,"width":…,"height":…,"ready":…}]}`.
///
/// The URL is the `src` resolved against the document, which is what a platform
/// player needs. The rect is the painted box in the page's own coordinates,
/// which are the shell's. An `<audio>` has no box and reports a zero rect.
///
/// `*out_json` is set to a string the caller frees with `sf_string_free`; it is
/// set to null on failure.
#[no_mangle]
pub extern "C" fn sf_page_media_json(page: *mut SFPage, out_json: *mut *mut c_char) -> SFStatus {
    if page.is_null() || out_json.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page or out_json");
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_media_json");
    }
    unsafe { *out_json = ptr::null_mut() };
    let page = unsafe { &mut *page };
    let Some(backend) = page.backend.as_mut() else {
        return err(SF_ERR_INVALID_HANDLE, "no page loaded");
    };
    let json = match backend.media_json() {
        Ok(json) => json,
        Err(e) => return err(SF_ERR_IO, &e),
    };
    hand_over(json, out_json, "the media snapshot")
}

/// Hand one element the picture the host paints for it, as straight RGBA8
/// (`width * height * 4` bytes).
///
/// A confined renderer decodes no picture itself (ADR 0066): its host owns the
/// player that shows the `<video>`. The page's own `captureStream()`, its
/// `drawImage(video)` and its frame callbacks answer the picture handed over
/// here, so a page records what is on screen and not a black box (ADR 0077).
///
/// A size that does not match `len` is refused: a picture of the wrong shape
/// would be a made-up one.
#[no_mangle]
pub extern "C" fn sf_page_media_picture(
    page: *mut SFPage,
    node: u32,
    width: u32,
    height: u32,
    rgba: *const u8,
    len: usize,
) -> SFStatus {
    if page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page");
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_media_picture");
    }
    if rgba.is_null() || width == 0 || height == 0 || width > 8192 || height > 8192 {
        return err(SF_ERR_IO, "a picture needs a size within 8192x8192");
    }
    if len != width as usize * height as usize * 4 {
        return err(SF_ERR_IO, "the picture's bytes do not match its size");
    }
    let pixels = unsafe { std::slice::from_raw_parts(rgba, len) }.to_vec();
    let page = unsafe { &mut *page };
    let Some(backend) = page.backend.as_mut() else {
        return err(SF_ERR_INVALID_HANDLE, "no page loaded");
    };
    match backend.media_picture(node, width, height, pixels) {
        Ok(()) => ok(),
        Err(e) => err(SF_ERR_IO, &e),
    }
}

/// The media elements whose page read a picture and the shell has not lent one
/// yet, as node ids (ADR 0077).
///
/// The demand is read at the moment of the read, not at the next painted frame:
/// the shell calls this on its own tick and lends a picture for each node, so a
/// page that waits for its first captured picture does not wait for a repaint.
/// `*out_count` is the number of ids written, at most `capacity`; ids beyond it
/// stay queued for the next call.
#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub extern "C" fn sf_page_media_demands(
    page: *mut SFPage,
    out_nodes: *mut u32,
    capacity: usize,
    out_count: *mut usize,
) -> SFStatus {
    if out_count.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null out_count");
    }
    unsafe { *out_count = 0 };
    if page.is_null() || (out_nodes.is_null() && capacity > 0) {
        return err(SF_ERR_INVALID_HANDLE, "null page or nodes");
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_media_demands");
    }
    let page = unsafe { &mut *page };
    let Some(backend) = page.backend.as_mut() else {
        return err(SF_ERR_INVALID_HANDLE, "no page loaded");
    };
    let demands = backend.take_media_demands();
    let taken = demands.len().min(capacity);
    if taken > 0 {
        unsafe { std::ptr::copy_nonoverlapping(demands.as_ptr(), out_nodes, taken) };
    }
    unsafe { *out_count = taken };
    ok()
}

/// Drive one element's transport: `play`, `pause`, or `seek` to `value`
/// seconds. The command runs where the element is, so its events still fire.
///
/// `*out_accepted` says whether the element took it. A node that is not a media
/// element, or a command this build does not know, answers false and no error:
/// the shell has no media there, which is not a failure of the call.
///
/// `*out_accepted` is set to false on failure.
#[no_mangle]
pub extern "C" fn sf_page_media_command(
    page: *mut SFPage,
    node: u32,
    utf8_command: *const c_char,
    value: f64,
    out_accepted: *mut bool,
) -> SFStatus {
    if out_accepted.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null out_accepted");
    }
    unsafe { *out_accepted = false };
    if page.is_null() || utf8_command.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null page or command");
    }
    if !on_owner_thread(unsafe { (*page).owner }) {
        return wrong_thread("sf_page_media_command");
    }
    let command = match unsafe { CStr::from_ptr(utf8_command) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(SF_ERR_INVALID_UTF8, "command not utf-8"),
    };
    if !value.is_finite() {
        return err(SF_ERR_IO, "non-finite seek position");
    }
    let page = unsafe { &mut *page };
    let Some(backend) = page.backend.as_mut() else {
        return err(SF_ERR_INVALID_HANDLE, "no page loaded");
    };
    match backend.media_command(node, command, value) {
        Ok(accepted) => {
            unsafe { *out_accepted = accepted };
            ok()
        }
        Err(e) => err(SF_ERR_IO, &e),
    }
}
