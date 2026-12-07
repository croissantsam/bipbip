//! FFI integration tests for the M1 render path.

use std::ffi::{c_char, CStr, CString};

use swiftforge_ffi::*;

const SF_ERR_UNIMPLEMENTED: i32 = 3;

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// These tests exercise the in-process engine; production requires a renderer.
fn in_process() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("SF_RENDERER", "in-process"));
}

fn make_engine() -> *mut SFEngine {
    in_process();
    let ua = cstr("test");
    let cfg = SFEngineConfig {
        user_agent: ua.as_ptr(),
        diagnostics: false,
    };
    let e = sf_engine_create(&cfg);
    sf_engine_set_in_process_allowed(e, true);
    assert!(!e.is_null());
    e
}

#[test]
fn load_file_renders_pixels() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    let path = cstr(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../fixtures/m1-static.html"));
    let st = sf_page_load_file(engine, page, path.as_ptr());
    assert_eq!(st.code, 0, "load_file failed: {:?}", last_err());

    let w = sf_page_width(page);
    let h = sf_page_height(page);
    assert!(w > 0 && h > 0, "expected non-zero surface");
    assert!(sf_page_node_count(page) > 1);
    assert!(sf_page_display_items(page) > 0);

    // Copy pixels and ensure not all white.
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let n = sf_page_copy_pixels(page, buf.as_mut_ptr(), buf.len());
    assert_eq!(n as u32, w * h * 4);
    let non_white = buf.chunks(4).filter(|p| p[0] != 255 || p[1] != 255 || p[2] != 255).count();
    assert!(non_white > 0, "expected some drawn pixels");

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn resize_renders_new_size() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    let path = cstr(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../fixtures/m1-static.html"));
    assert_eq!(sf_page_load_file(engine, page, path.as_ptr()).code, 0);

    let st = sf_page_set_viewport(engine, page, 400, 300, 1.0);
    assert_eq!(st.code, 0);
    assert_eq!(sf_page_width(page), 400);
    assert_eq!(sf_page_height(page), 300);

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn file_url_scheme_loads() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    let url = cstr(concat!(
        "file://",
        env!("CARGO_MANIFEST_DIR"),
        "/../../../fixtures/m1-static.html"
    ));
    let st = sf_page_load_url(engine, page, url.as_ptr());
    assert_eq!(st.code, 0, "file url failed: {:?}", last_err());
    assert!(sf_page_width(page) > 0);

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn http_url_is_unimplemented() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    // A non-http(s)/file scheme is still unimplemented.
    let url = cstr("ftp://example.com/");
    let st = sf_page_load_url(engine, page, url.as_ptr());
    assert_eq!(st.code, SF_ERR_UNIMPLEMENTED);
    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

fn last_err() -> String {
    unsafe {
        let p = sf_engine_last_error();
        if p.is_null() {
            "<none>".into()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

// Keep the c_char import used on all toolchains.
#[allow(dead_code)]
fn _touch(_: *const c_char) {}