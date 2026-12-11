//! Link previews, targets and hover repaints across the process split.

mod ffi_remote_support;

use ffi_remote_support::*;

/// A link preview and a link's `target` cross the process split: the renderer
/// answers the hit test, and the click that follows carries the target to the
/// embedder.
#[test]
fn a_link_preview_and_target_cross_the_process_split() {
    let _serial = serial();
    let server = TestServer::bind();
    let port = server.port();
    server.route(
        "/",
        "<!doctype html><html><body style='margin:0'>\
         <a href='/next' target='_blank' style='display:block;width:200px;height:100px'>a</a>\
         <a href='/plain' style='display:block;width:200px;height:100px'>b</a>\
         </body></html>",
    );
    server.route("/next", "<!doctype html><html><body>next</body></html>");
    server.route("/plain", "<!doctype html><html><body>plain</body></html>");

    let (engine, page) = remote_page();
    let url = CString::new(format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "load failed: {}",
        last_error()
    );

    let mut link = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    assert!(
        sf_page_pointer(page, 10.0, 10.0, &mut link),
        "the pointer move reported no change"
    );
    let preview = unsafe { CStr::from_ptr(link.url) }
        .to_str()
        .unwrap()
        .to_string();
    assert!(preview.ends_with("/next"), "unexpected link: {preview}");
    assert_eq!(
        unsafe { CStr::from_ptr(link.target) }.to_str().unwrap(),
        "_blank"
    );
    assert!(link.referrer_policy.is_null());

    // The control: the link below names no target.
    assert!(sf_page_pointer(page, 10.0, 150.0, &mut link));
    assert!(link.target.is_null(), "a link without target named one");

    // Following the blank link carries the target with the navigation.
    let mut clicked = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    assert!(sf_page_click_navigation(page, 10.0, 10.0, &mut clicked));
    assert_eq!(
        unsafe { CStr::from_ptr(clicked.target) }.to_str().unwrap(),
        "_blank"
    );
    assert!(unsafe { CStr::from_ptr(clicked.url) }
        .to_str()
        .unwrap()
        .ends_with("/next"));

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// A pointer over an isolated frame is relayed in the frame's own coordinates:
/// the child repaints, but the top document still owns the link preview, so the
/// answer carries no link (the in-process hit test stops at the frame box too).
#[test]
fn a_pointer_over_an_isolated_frame_repaints_without_a_link_preview() {
    let _serial = serial();
    let server = TestServer::bind();
    let port = server.port();
    // `localhost` and `127.0.0.1` are two sites under the phase-1 rule, and the
    // frame sits at an offset so a relay that forgot to translate the point
    // would land outside the child's link.
    let frame_url = format!("http://localhost:{port}/frame");
    server.route(
        "/frame",
        "<html><body style='margin:0;background:#ffffff'>\
         <a href='/target' style='display:block;width:80px;height:40px;background:#00ff00'></a>\
         </body></html>",
    );
    server.route(
        "/",
        &format!(
            "<!doctype html><html><body style='margin:0;background:#ffffff'>\
             <iframe src=\"{frame_url}\" style='position:absolute;left:100px;top:60px;\
             width:120px;height:80px;border:0'></iframe>\
             <a href='/top' style='position:absolute;left:0;top:200px;display:block;\
             width:120px;height:40px'>top</a></body></html>"
        ),
    );
    server.route("/target", "target");
    server.route("/top", "top");

    let (engine, page) = remote_page();
    assert_eq!(
        sf_page_set_frame_isolation(page, true).code,
        0,
        "enabling frame isolation failed: {}",
        last_error()
    );
    let url = CString::new(format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "load failed: {}",
        last_error()
    );

    // The child paints its link box green; wait for it the way a repaint would.
    wait_for_isolated_frame(page, 110, 70);

    let mut navigation = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    // Entering the frame starts the child's hover on its link.
    assert!(
        sf_page_pointer(page, 110.0, 70.0, &mut navigation),
        "the frame's hover was not relayed"
    );
    assert!(
        navigation.url.is_null(),
        "an isolated frame must not preview its link in the top document"
    );

    // Still over the frame, now off the link: the top document's hover set does
    // not change, so only the child's can explain this repaint.
    assert!(
        sf_page_pointer(page, 210.0, 130.0, &mut navigation),
        "the frame's own hover change was not relayed"
    );
    assert!(
        navigation.url.is_null(),
        "an isolated frame must not preview its link in the top document"
    );

    // Outside the frame, the top document's own link still previews.
    assert!(
        sf_page_pointer(page, 10.0, 210.0, &mut navigation),
        "the top document's hover did not repaint"
    );
    assert!(
        unsafe { CStr::from_ptr(navigation.url) }
            .to_str()
            .unwrap()
            .ends_with("/top"),
        "the top document lost its link preview"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// A new-tab click resolves a link inside an isolated frame without following
/// it there: the shell gets the URL and target, and the frame keeps its
/// document.
#[test]
fn a_new_tab_click_in_an_isolated_frame_opens_it_instead_of_navigating() {
    let _serial = serial();
    let (_server, engine, page) = isolated_frame_page();

    // The top document has no link at that point (only the iframe box), so a
    // resolved `/target` can only come from the frame's own document.
    let mut navigation = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };
    assert!(
        sf_page_click_new_tab(page, 110.0, 70.0, &mut navigation),
        "the frame's link was not resolved for a new tab"
    );
    let opened = unsafe { CStr::from_ptr(navigation.url) }
        .to_str()
        .unwrap()
        .to_string();
    assert!(opened.ends_with("/target"), "unexpected new-tab URL: {opened}");
    assert_eq!(
        unsafe { CStr::from_ptr(navigation.target) }.to_str().unwrap(),
        "_blank"
    );

    assert_frame_kept_its_document(page);

    // Control: a followed click on the plain link below does navigate the
    // frame, so the green pixel above would have shown it.
    assert_plain_link_navigates_frame(page);

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// A plain click on `target="_blank"` inside an isolated frame reaches the
/// embedder, which opens a tab, instead of loading the link in the frame.
#[test]
fn a_blank_link_in_an_isolated_frame_reaches_the_embedder_without_navigating() {
    let _serial = serial();
    let (_server, engine, page) = isolated_frame_page();

    assert_link_opens_tab(page, 110.0, 70.0, "_blank");

    // Control: the plain link below is navigated by the frame itself, so the
    // pixel check above would have seen a navigation.
    assert_plain_link_navigates_frame(page);

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// A named target has no browsing context to reuse in the shell, so a click on
/// it inside an isolated frame opens a tab instead of navigating the frame.
#[test]
fn a_named_target_link_in_an_isolated_frame_reaches_the_embedder_without_navigating() {
    let _serial = serial();
    let (_server, engine, page) = isolated_frame_page();

    assert_link_opens_tab(page, 110.0, 160.0, "nom");

    assert_plain_link_navigates_frame(page);

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// `:hover` crosses the process split: the renderer decides what is under the
/// pointer, and the repaint it triggers reaches the shell's pixels.
#[test]
fn a_hover_rule_repaints_the_renderers_page() {
    let _serial = serial();
    let server = TestServer::bind();
    let port = server.port();
    server.route(
        "/",
        "<!doctype html><html><body style='margin:0'><style>\
         div { width: 200px; height: 150px; background: #ff0000 }\
         div:hover { background: #00ff00 }\
         </style><div></div></body></html>",
    );

    let (engine, page) = remote_page();
    let url = CString::new(format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "load failed: {}",
        last_error()
    );

    let (width, height) = (sf_page_width(page), sf_page_height(page));
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let copied = sf_page_copy_pixels(page, pixels.as_mut_ptr(), pixels.len());
    assert_eq!(copied, pixels.len(), "pixel copy was short");
    assert_eq!(green(&pixels), 0, "the div starts red");

    assert!(
        sf_page_pointer(page, 10.0, 10.0, std::ptr::null_mut()),
        "the hover must repaint"
    );
    let copied = sf_page_copy_pixels(page, pixels.as_mut_ptr(), pixels.len());
    assert_eq!(copied, pixels.len(), "pixel copy was short");
    assert!(
        green(&pixels) > 1000,
        "the hover rule did not reach the shell's pixels: {} green",
        green(&pixels)
    );

    assert!(
        !sf_page_pointer(page, 15.0, 15.0, std::ptr::null_mut()),
        "the same element under the pointer must not repaint again"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}
