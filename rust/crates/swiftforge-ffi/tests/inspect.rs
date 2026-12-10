//! The C calls that hand a page's accessibility tree and find results to the
//! shell, and the one that saves a URL to a file.
//!
//! Why these tests exist: the shell's VoiceOver view and find bar read JSON that
//! crosses the ABI, so the boundary must be proven here — the string must be the
//! page's own (a hidden box absent, every match with its rect), the caller must
//! be able to free it, and a page that is not there must be refused instead of
//! answered with an empty tree.
//!
//! The renderer-process half of each call (`QueryKind::AccessibilityJson`,
//! `QueryKind::FindJson`) is not exercised here: these tests run the in-process
//! engine, and the renderer needs its own binary.

use std::ffi::{c_char, CStr, CString};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::ptr;

use swiftforge_ffi::*;

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// These tests exercise the in-process engine; production requires a renderer.
fn in_process() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("SF_RENDERER", "in-process"));
}

fn make_page() -> (*mut SFEngine, *mut SFPage) {
    in_process();
    let ua = cstr("test");
    let cfg = SFEngineConfig {
        user_agent: ua.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&cfg);
    sf_engine_set_in_process_allowed(engine, true);
    let page = sf_page_create(engine);
    (engine, page)
}

/// Load `html` from a temporary file and return the page showing it.
fn page_with(html: &str) -> (*mut SFEngine, *mut SFPage) {
    let (engine, page) = make_page();
    let path = std::env::temp_dir().join(format!(
        "sf-ffi-inspect-{}-{}.html",
        std::process::id(),
        html.len()
    ));
    std::fs::write(&path, html).expect("write the fixture");
    let file = cstr(path.to_str().expect("utf-8 path"));
    let st = sf_page_load_file(engine, page, file.as_ptr());
    assert_eq!(st.code, 0, "load failed: {:?}", last_err());
    let _ = std::fs::remove_file(&path);
    (engine, page)
}

/// Take a string the ABI handed over, read it, and free it.
unsafe fn take_string(text: *mut c_char) -> String {
    assert!(!text.is_null(), "the call answered no string: {:?}", last_err());
    let owned = CStr::from_ptr(text).to_string_lossy().into_owned();
    sf_string_free(text);
    owned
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

#[test]
fn the_accessibility_json_carries_the_roles_the_names_and_the_frames() {
    let html = "<html><body><h1>Report</h1><button id='go'>Save it</button>\
                <div style='display: none'>secret</div></body></html>";
    let (engine, page) = page_with(html);

    let mut json = ptr::null_mut();
    let st = sf_page_accessibility_json(page, &mut json);
    assert_eq!(st.code, 0, "{:?}", last_err());
    let json = unsafe { take_string(json) };

    assert!(json.contains("\"role\":\"button\""), "no button role: {json}");
    assert!(
        json.contains("\"name\":\"Save it\""),
        "the button's name is not in the tree: {json}"
    );
    assert!(
        json.contains("\"role\":\"heading\""),
        "no heading role: {json}"
    );
    assert!(
        json.contains("\"frame\":{\"x\":"),
        "a node carries no frame: {json}"
    );
    assert!(
        !json.contains("secret"),
        "a display:none box or its text was exposed: {json}"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn a_find_query_reports_every_match_with_its_rectangle() {
    let (engine, page) = page_with("<html><body><p>banana bandana</p></body></html>");

    let query = cstr("ban");
    let mut json = ptr::null_mut();
    let st = sf_page_find_json(page, query.as_ptr(), &mut json);
    assert_eq!(st.code, 0, "{:?}", last_err());
    let json = unsafe { take_string(json) };

    assert_eq!(
        json.matches("\"rect\":").count(),
        2,
        "two words carry the query: {json}"
    );
    assert!(json.contains("\"index\":0"), "no current match: {json}");
    assert!(
        json.contains("\"text\":\"ban\""),
        "the match is not the text the page paints: {json}"
    );

    // A query nothing carries answers an empty list, not an error.
    let missing = cstr("zzz");
    let mut empty = ptr::null_mut();
    assert_eq!(sf_page_find_json(page, missing.as_ptr(), &mut empty).code, 0);
    let empty = unsafe { take_string(empty) };
    assert!(empty.contains("\"matches\":[]"), "unexpected: {empty}");

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn a_null_page_is_refused_and_answers_no_string() {
    let mut json = ptr::null_mut();
    assert_ne!(
        sf_page_accessibility_json(ptr::null_mut(), &mut json).code,
        0,
        "a null page must be refused"
    );
    assert!(json.is_null(), "a refused call still handed a string over");

    let query = cstr("x");
    let mut found = ptr::null_mut();
    assert_ne!(sf_page_find_json(ptr::null_mut(), query.as_ptr(), &mut found).code, 0);
    assert!(found.is_null());
}

#[test]
fn a_page_with_no_document_is_refused_rather_than_answered_empty() {
    let (engine, page) = make_page();
    let mut json = ptr::null_mut();
    assert_ne!(
        sf_page_accessibility_json(page, &mut json).code,
        0,
        "a page with no document must be refused"
    );
    assert!(json.is_null());
    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn a_download_writes_the_bytes_and_reports_progress() {
    let payload: Vec<u8> = (0..30_000u32).map(|i| (i % 241) as u8).collect();
    let (url, server) = serve_once(payload.clone());

    let (engine, page) = make_page();
    let url = cstr(&url);
    let dir = std::env::temp_dir().join(format!("sf-ffi-download-{}", std::process::id()));
    let dest = dir.join("payload.bin");
    let dest_c = cstr(dest.to_str().expect("utf-8 path"));

    let mut ticks: Vec<u64> = Vec::new();
    let mut bytes: u64 = 0;
    let st = sf_page_download(
        page,
        url.as_ptr(),
        dest_c.as_ptr(),
        Some(record_progress),
        &mut ticks as *mut Vec<u64> as *mut std::ffi::c_void,
        &mut bytes,
    );
    assert_eq!(st.code, 0, "download failed: {:?}", last_err());
    assert_eq!(bytes, payload.len() as u64);
    assert_eq!(
        std::fs::read(&dest).expect("the file is on disk"),
        payload,
        "the bytes on disk are the bytes served"
    );
    assert!(
        ticks.len() >= 2,
        "progress is reported as the bytes land: {ticks:?}"
    );
    assert_eq!(*ticks.last().expect("progress was reported"), bytes);

    let _ = std::fs::remove_dir_all(&dir);
    server.join().expect("the test server ends");
    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// The progress callback the download test passes: it records every total.
extern "C" fn record_progress(user_data: *mut std::ffi::c_void, _page: *mut SFPage, received: u64) {
    let ticks = unsafe { &mut *(user_data as *mut Vec<u64>) };
    ticks.push(received);
}

/// Serve `body` once over loopback HTTP and answer its URL and its thread.
fn serve_once(body: Vec<u8>) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("local address").port();
    let handle = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().expect("one connection");
        let mut request = [0u8; 1024];
        let _ = socket.read(&mut request);
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/octet-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        );
        socket
            .write_all(head.as_bytes())
            .and_then(|_| socket.write_all(&body))
            .expect("write the answer");
    });
    (format!("http://127.0.0.1:{port}/payload.bin"), handle)
}
