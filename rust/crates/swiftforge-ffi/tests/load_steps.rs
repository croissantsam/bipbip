//! A load the ABI steps (ADR 0054, D1): begin, pump, cancel, and the id the
//! shell paints its stop button from.
//!
//! These tests drive the in-process engine against a real HTTP server on
//! localhost, so a commit here means bytes arrived over a socket, not a table
//! lookup.

use std::ffi::{CStr, CString};
use std::io::{Read, Write};
use std::net::TcpListener;

use swiftforge_ffi::*;

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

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
    let engine = sf_engine_create(&cfg);
    sf_engine_set_in_process_allowed(engine, true);
    assert!(!engine.is_null());
    engine
}

fn last_err() -> String {
    let p = sf_engine_last_error();
    if p.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

fn damage_fixture() -> CString {
    cstr(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../fixtures/damage.html"
    ))
}

/// Serve one HTTP/1.1 response on a local port and return its URL.
///
/// The handler answers every request with the same document, so a page that
/// asks for nothing else gets its bytes in one hop.
fn serve_once(html: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                html.len(),
                html
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    format!("http://127.0.0.1:{port}/")
}

/// A checksum of the whole frame the page shows, read through the call the
/// shell uses to patch its buffer. It copies the region whether or not the frame
/// changed, which is what a "the pixels are the same" test needs.
fn frame_sum(page: *mut SFPage) -> (u64, usize) {
    let width = sf_page_width(page);
    let height = sf_page_height(page);
    let stride = width as usize * 4;
    let mut out = vec![0u8; stride.max(4) * (height as usize).max(1)];
    let bytes = sf_page_copy_pixels_rect(
        page,
        0,
        0,
        width,
        height,
        stride,
        out.as_mut_ptr(),
        out.len(),
    );
    let sum = out[..bytes.min(out.len())].iter().map(|b| *b as u64).sum();
    (sum, bytes)
}

#[test]
fn a_stepped_load_fetches_the_document_and_commits_it() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    let url = serve_once(
        "<html><body style='margin:0'><h1>stepped</h1><p>over a socket</p></body></html>",
    );
    let url_c = cstr(&url);
    let mut id = 0u64;

    let st = sf_page_begin_load(engine, page, url_c.as_ptr(), std::ptr::null(), &mut id);
    assert_eq!(st.code, 0, "begin: {}", last_err());
    assert!(id != 0, "a load id is never 0");
    assert_eq!(
        sf_page_current_load(engine, page),
        id,
        "the page reports the load in flight"
    );

    let st = sf_page_pump_load(engine, page, 0);
    assert_eq!(st.code, 0, "pump: {}", last_err());
    assert_eq!(
        sf_page_current_load(engine, page),
        0,
        "a committed load is no longer in flight"
    );

    let (w, h) = (sf_page_width(page), sf_page_height(page));
    assert!(w > 0 && h > 0, "the document painted a surface");
    let (sum, bytes) = frame_sum(page);
    assert!(bytes > 0 && sum > 0, "the frame has pixels");

    // The address took the URL at commit, not at begin.
    let addr = sf_page_current_url(page);
    assert!(!addr.is_null(), "the page has an address");
    let addr = unsafe { CStr::from_ptr(addr) }.to_string_lossy().into_owned();
    assert!(
        addr.contains("127.0.0.1"),
        "the address is the committed URL, saw {addr}"
    );
}

#[test]
fn a_stopped_load_answers_cancelled_and_keeps_the_old_page() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    let path = damage_fixture();
    assert_eq!(
        sf_page_load_file(engine, page, path.as_ptr()).code,
        0,
        "load: {}",
        last_err()
    );
    let before = frame_sum(page);
    assert!(before.0 > 0, "the first page shows pixels");
    let addr_before = unsafe { CStr::from_ptr(sf_page_current_url(page)) }
        .to_string_lossy()
        .into_owned();

    // A load that would never answer: the flag is checked before the fetch, so
    // the transport is not reached at all.
    let url = cstr("http://127.0.0.1:1/");
    let mut load = 0u64;
    assert_eq!(
        sf_page_begin_load(engine, page, url.as_ptr(), std::ptr::null(), &mut load).code,
        0,
        "{}",
        last_err()
    );
    assert_eq!(sf_page_cancel_load(engine, page, load).code, 0, "{}", last_err());
    let st = sf_page_pump_load(engine, page, 0);
    assert_eq!(st.code, 8, "a stopped load answers SF_ERR_CANCELLED");
    assert!(last_err().contains("stopped"), "{}", last_err());
    assert_eq!(sf_page_current_load(engine, page), 0, "nothing is in flight");

    let after = frame_sum(page);
    assert_eq!(
        before, after,
        "a stopped load leaves the page that was on screen"
    );
    let addr_after = unsafe { CStr::from_ptr(sf_page_current_url(page)) }
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        addr_before, addr_after,
        "a stopped load does not change the address bar"
    );
}

#[test]
fn an_id_that_is_not_the_current_load_is_refused() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    let url = cstr("http://127.0.0.1:1/");
    let mut load = 0u64;
    assert_eq!(
        sf_page_begin_load(engine, page, url.as_ptr(), std::ptr::null(), &mut load).code,
        0,
        "{}",
        last_err()
    );

    let wrong = sf_page_cancel_load(engine, page, load + 1);
    assert_eq!(wrong.code, 6, "an unknown id is an invalid argument");
    assert_eq!(
        sf_page_current_load(engine, page),
        load,
        "the refused call did not stop the load"
    );

    assert_eq!(sf_page_cancel_load(engine, page, load).code, 0);
    assert_eq!(sf_page_pump_load(engine, page, 0).code, 8);
}

#[test]
fn a_second_begin_is_refused_while_one_load_is_in_flight() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    let url = cstr("http://127.0.0.1:1/");
    let mut first = 0u64;
    assert_eq!(
        sf_page_begin_load(engine, page, url.as_ptr(), std::ptr::null(), &mut first).code,
        0,
        "{}",
        last_err()
    );
    let mut second = 0u64;
    let st = sf_page_begin_load(engine, page, url.as_ptr(), std::ptr::null(), &mut second);
    assert_eq!(st.code, 6, "one load per page");
    assert!(last_err().contains("already in flight"), "{}", last_err());
    assert_eq!(sf_page_current_load(engine, page), first);
}

#[test]
fn pumping_and_cancelling_with_no_load_is_refused() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    assert_eq!(sf_page_current_load(engine, page), 0);
    assert_eq!(sf_page_pump_load(engine, page, 0).code, 6);
    assert!(last_err().contains("no load"), "{}", last_err());
    assert_eq!(sf_page_cancel_load(engine, page, 7).code, 6);
}

#[test]
fn a_file_url_cannot_be_stepped() {
    let engine = make_engine();
    let page = sf_page_create(engine);
    let url = cstr("file:///tmp/nothing.html");
    let mut load = 0u64;
    let st = sf_page_begin_load(engine, page, url.as_ptr(), std::ptr::null(), &mut load);
    assert_eq!(st.code, 3, "only http(s) loads are stepped");
    assert_eq!(load, 0, "a refused begin writes no id");
}
