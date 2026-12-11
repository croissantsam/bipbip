//! The C ABI against a renderer process: the default path, isolation, a face and a crash reason crossing the split.

mod ffi_remote_support;

use ffi_remote_support::*;

#[test]
fn c_abi_runs_on_the_renderer_process() {
    let _serial = serial();
    // No switch: a production page must find and use a renderer by default.
    std::env::remove_var("SF_RENDERER");
    // An explicitly selected renderer (e.g. the copy inside the app bundle)
    // wins, so this test can also verify a packaged binary.
    let renderer = std::env::var("SF_RENDERER_BIN")
        .ok()
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_swiftforge-renderer")));
    std::env::set_var("SF_RENDERER_BIN", &renderer);

    let user_agent = CString::new("swiftforge-test").unwrap();
    let config = SFEngineConfig {
        user_agent: user_agent.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&config);
    assert!(!engine.is_null(), "engine creation failed");

    let page = sf_page_create(engine);
    assert!(!page.is_null(), "page creation failed");
    assert!(
        sf_page_is_remote(page),
        "SF_RENDERER=1 should have produced a renderer process (check sf_engine_last_error)"
    );

    let path: PathBuf = std::env::temp_dir().join("swiftforge-remote-ffi.html");
    std::fs::write(
        &path,
        "<html><body><div style='height:2000px'></div><script>\
         document.body.style.backgroundColor = '#00ff00'; window.n = 7;</script></body></html>",
    )
    .unwrap();
    let c_path = CString::new(path.to_string_lossy().as_ref()).unwrap();
    let status = sf_page_load_file(std::ptr::null_mut(), page, c_path.as_ptr());
    assert_eq!(status.code, 0, "load failed");

    let (width, height) = (sf_page_width(page), sf_page_height(page));
    assert!(
        width > 0 && height > 0,
        "the renderer sent no frame: {width}x{height}"
    );
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let copied = sf_page_copy_pixels(page, pixels.as_mut_ptr(), pixels.len());
    assert_eq!(copied, pixels.len(), "pixel copy was short");
    assert!(
        green(&pixels) > 1000,
        "the page's script ran in the renderer but its green never reached the shell: {} px",
        green(&pixels)
    );

    let number = CString::new("window.n + 1").unwrap();
    assert_eq!(sf_page_eval_number(page, number.as_ptr()), 8.0);
    let text = CString::new("String(window.n)").unwrap();
    let out = sf_page_eval_string(page, text.as_ptr());
    assert!(!out.is_null(), "eval_string returned null");
    assert_eq!(unsafe { CStr::from_ptr(out) }.to_str().unwrap(), "7");
    assert!(sf_page_node_count(page) > 3, "node count came back empty");

    // Per-frame state is cached, so a scroll is followed by a cached read.
    sf_page_set_scroll(page, 120.0);
    let scrolled = sf_page_scroll_y(page);
    assert!(
        (scrolled - 120.0).abs() < 0.5,
        "scroll_y after scrolling to 120: {scrolled}"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
    let _ = std::fs::remove_file(&path);
}

/// The shell's switch for out-of-process iframes: a cross-site frame leaves the
/// parent's renderer, gets its own process, and its pixels arrive composited in
/// the frame the shell reads.
#[test]
fn c_abi_isolates_cross_site_frames() {
    let _serial = serial();
    std::env::set_var("SF_RENDERER", "1");
    let renderer = std::env::var("SF_RENDERER_BIN")
        .ok()
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_swiftforge-renderer")));
    std::env::set_var("SF_RENDERER_BIN", &renderer);

    let server = TestServer::bind();
    let port = server.port();
    // `localhost` and `127.0.0.1` are two sites under the phase-1 rule (scheme +
    // exact host), so this frame is cross-site and both hosts resolve locally.
    let frame_url = format!("http://localhost:{port}/frame");
    server.route(
        "/frame",
        "<html><body style='margin:0'>\
         <div style='width:120px;height:80px;background-color:#00ff00'></div>\
         </body></html>",
    );
    server.route(
        "/",
        &format!(
            "<!doctype html><html><body style=\"margin:0;background:#ffffff\">\
             <iframe src=\"{frame_url}\" style=\"width:120px;height:80px;border:0\"></iframe>\
             <div style=\"height:600px\"></div></body></html>"
        ),
    );

    let user_agent = CString::new("swiftforge-test").unwrap();
    let config = SFEngineConfig {
        user_agent: user_agent.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&config);
    assert!(!engine.is_null(), "engine creation failed");
    let page = sf_page_create(engine);
    assert!(!page.is_null(), "page creation failed");
    assert!(
        sf_page_is_remote(page),
        "frame isolation needs the renderer process"
    );

    // Opt-in: the shell asks for isolation before the document loads.
    let status = sf_page_set_frame_isolation(page, true);
    assert_eq!(status.code, 0, "enabling frame isolation failed: {}", last_error());

    let url = CString::new(format!("http://127.0.0.1:{port}/")).unwrap();
    let status = sf_page_load_url(engine, page, url.as_ptr());
    assert_eq!(status.code, 0, "load failed: {}", last_error());

    // The parent's first frame reports the box; the child's pixels arrive once
    // its own process has rendered, so poll (bounded) the way a shell repaint
    // would.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        sf_page_render(page);
        let width = sf_page_width(page);
        let height = sf_page_height(page);
        assert!(width > 0 && height > 0, "the renderer sent no frame");
        let mut frame = vec![0u8; (width * height * 4) as usize];
        let copied = sf_page_copy_pixels(page, frame.as_mut_ptr(), frame.len());
        assert_eq!(copied, frame.len(), "pixel copy was short");

        let inside = pixel(&frame, width, 10, 10);
        if green_in(inside) {
            assert_eq!(
                sf_page_child_frames(page),
                1,
                "the frame painted but got no process of its own"
            );
            let below = pixel(&frame, width, 10, 100);
            assert!(
                below[0] > 200 && below[1] > 200 && below[2] > 200,
                "the page below the frame box is not white: {below:?}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the isolated frame never painted: {} child frame(s), pixel {:?}, green px {}, {}",
            sf_page_child_frames(page),
            inside,
            green(&frame),
            last_error()
        );
    }

    // Opt-in, not default: the same page without the call keeps its frame
    // inside the parent's renderer, exactly as before.
    let control = sf_page_create(engine);
    assert!(!control.is_null(), "control page creation failed");
    let status = sf_page_load_url(engine, control, url.as_ptr());
    assert_eq!(status.code, 0, "control load failed: {}", last_error());
    assert_eq!(
        sf_page_child_frames(control),
        0,
        "isolation must stay opt-in"
    );

    sf_page_destroy(engine, control);
    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// The face crosses the process split: the renderer's frame carries the family,
/// weight and slope through IPC, and the JSON the shell reads has them.
#[test]
fn the_resolved_face_crosses_the_process_split() {
    let _serial = serial();
    let server = TestServer::bind();
    let port = server.port();
    server.route(
        "/",
        "<!doctype html><p style='font-family: Menlo; font-weight: 700; font-style: italic; \
         margin: 0'>Face</p>",
    );

    let (engine, page) = remote_page();
    let url = CString::new(format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "load failed: {}",
        last_error()
    );

    let json = unsafe { CStr::from_ptr(sf_page_text_runs_json(page)) }
        .to_string_lossy()
        .into_owned();
    assert!(json.contains("\"family\":\"Menlo\""), "{json}");
    assert!(json.contains("\"weight\":700"), "{json}");
    assert!(json.contains("\"italic\":true"), "{json}");

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// The reason a renderer died crosses the C ABI: the shell reads it with
/// `sf_page_crash_reason` and shows that instead of a generic message.
#[cfg(target_os = "macos")]
#[test]
fn c_abi_reports_why_the_renderer_died() {
    use std::ffi::c_void;

    extern "C" {
        fn proc_listchildpids(ppid: i32, buffer: *mut c_void, size: i32) -> i32;
        fn proc_name(pid: i32, buffer: *mut c_void, size: u32) -> i32;
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGKILL: i32 = 9;

    let _serial = serial();
    let dir = std::env::temp_dir().join(format!("sf-crash-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let document = dir.join("page.html");
    std::fs::write(&document, "<html><body><p>alive</p></body></html>").expect("page");

    let (engine, page) = remote_page();
    let path = CString::new(document.to_string_lossy().into_owned()).expect("path");
    let status = sf_page_load_file(engine, page, path.as_ptr());
    assert_eq!(status.code, 0, "load failed: {}", last_error());

    let mut pids = [0i32; 32];
    let filled = unsafe {
        proc_listchildpids(
            std::process::id() as i32,
            pids.as_mut_ptr() as *mut c_void,
            std::mem::size_of_val(&pids) as i32,
        )
    };
    // A count of pids, zero-padded to the buffer: entries past it stay 0.
    let count = (filled.max(0) as usize).min(pids.len());
    let renderers: Vec<i32> = pids[..count]
        .iter()
        .copied()
        .filter(|pid| {
            let mut name = [0u8; 64];
            let length = unsafe {
                proc_name(*pid, name.as_mut_ptr() as *mut c_void, name.len() as u32)
            };
            length > 0
                && String::from_utf8_lossy(&name[..length as usize]).contains("swiftforge-renderer")
        })
        .collect();
    assert!(!renderers.is_empty(), "the tab runs in its own process");
    for pid in &renderers {
        unsafe { kill(*pid, SIGKILL) };
    }

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut reason = None;
    while Instant::now() < deadline {
        sf_page_render(page);
        let raw = sf_page_crash_reason(page);
        if !raw.is_null() {
            reason = Some(unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned());
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let reason = reason.expect("the reason must cross the C ABI");
    assert!(reason.contains("renderer"), "reason = {reason}");

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
    let _ = std::fs::remove_dir_all(&dir);
}
