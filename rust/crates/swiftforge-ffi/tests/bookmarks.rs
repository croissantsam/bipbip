//! M10 bookmarks over the FFI: add, enumerate with stable ids, remove.

use std::ffi::{CStr, CString};

use swiftforge_ffi::*;

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// These tests exercise the in-process engine; production requires a renderer.
fn in_process() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("SF_RENDERER", "in-process"));
}

fn make() -> *mut SFEngine {
    in_process();
    let ua = cstr("t");
    let cfg = SFEngineConfig {
        user_agent: ua.as_ptr(),
        diagnostics: false,
    };
    let e = sf_engine_create(&cfg);
    assert!(!e.is_null(), "engine");
    sf_engine_set_in_process_allowed(e, true);
    e
}

fn add(engine: *mut SFEngine, title: &str, url: &str) -> usize {
    let t = cstr(title);
    let u = cstr(url);
    sf_engine_add_bookmark(engine, t.as_ptr(), u.as_ptr())
}

/// The JSON snapshot, copied out of the thread-local buffer before the next
/// call can overwrite it.
fn json(engine: *mut SFEngine) -> String {
    let p = sf_engine_bookmarks_json(engine);
    assert!(!p.is_null(), "bookmarks json");
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

#[test]
fn adding_listing_and_removing_bookmarks_keeps_order_and_ids() {
    let engine = make();

    assert_eq!(add(engine, "First", "https://first.test/"), 1);
    assert_eq!(add(engine, "Second", "https://second.test/a"), 2);
    assert_eq!(add(engine, "Third", "https://third.test/b"), 3);
    assert_eq!(sf_engine_bookmark_count(engine), 3);

    assert_eq!(
        json(engine),
        "[\
         {\"id\":1,\"title\":\"First\",\"url\":\"https://first.test/\"},\
         {\"id\":2,\"title\":\"Second\",\"url\":\"https://second.test/a\"},\
         {\"id\":3,\"title\":\"Third\",\"url\":\"https://third.test/b\"}\
         ]",
        "bookmarks are listed in the order they were added, with their ids"
    );

    // Removing the middle one leaves the others' identities alone.
    assert_eq!(sf_engine_remove_bookmark(engine, 2).code, 0, "removal");
    assert_eq!(sf_engine_bookmark_count(engine), 2);
    assert_eq!(
        json(engine),
        "[\
         {\"id\":1,\"title\":\"First\",\"url\":\"https://first.test/\"},\
         {\"id\":3,\"title\":\"Third\",\"url\":\"https://third.test/b\"}\
         ]",
        "the surviving bookmarks keep their ids and order"
    );

    // An id that is gone (or never existed) is an error, not a silent no-op.
    assert_eq!(
        sf_engine_remove_bookmark(engine, 2).code,
        6,
        "removing an unknown id reports SF_ERR_INVALID_ARG"
    );
    assert_eq!(
        sf_engine_remove_bookmark(engine, 99).code,
        6,
        "an id that was never assigned is refused too"
    );
    assert_eq!(sf_engine_bookmark_count(engine), 2, "the list is unchanged");

    // A new bookmark gets a fresh id: ids are never reused after a removal.
    assert_eq!(add(engine, "Fourth", "https://fourth.test/"), 3);
    assert_eq!(
        json(engine),
        "[\
         {\"id\":1,\"title\":\"First\",\"url\":\"https://first.test/\"},\
         {\"id\":3,\"title\":\"Third\",\"url\":\"https://third.test/b\"},\
         {\"id\":4,\"title\":\"Fourth\",\"url\":\"https://fourth.test/\"}\
         ]",
        "ids are monotonic, so a removed bookmark's id is never handed out again"
    );
}

#[test]
fn titles_and_urls_are_json_escaped() {
    let engine = make();
    add(engine, "A \"quoted\" \\ title", "https://x.test/?q=\"v\"");
    assert_eq!(
        json(engine),
        "[{\"id\":1,\"title\":\"A \\\"quoted\\\" \\\\ title\",\
          \"url\":\"https://x.test/?q=\\\"v\\\"\"}]",
        "quotes and backslashes are escaped, so the snapshot is parseable JSON"
    );
}

#[test]
fn an_empty_engine_lists_no_bookmarks() {
    let engine = make();
    assert_eq!(json(engine), "[]");
    assert_eq!(sf_engine_bookmark_count(engine), 0);
}

#[test]
fn a_null_engine_answers_empty_and_refuses_mutation() {
    assert_eq!(sf_engine_bookmark_count(std::ptr::null_mut()), 0);
    assert!(sf_engine_bookmarks_json(std::ptr::null_mut()).is_null());
    assert_eq!(
        sf_engine_remove_bookmark(std::ptr::null_mut(), 1).code,
        1,
        "SF_ERR_INVALID_HANDLE"
    );
}
