//! Referrer policies the renderer reads and the browser broker applies to the loads it makes.

mod ffi_remote_support;

use ffi_remote_support::*;

/// A document's `<meta name="referrer">`, read by the renderer, reaches the
/// browser broker: the subresource request the browser makes for it carries no
/// `Referer`.
#[test]
fn meta_referrer_policy_reaches_the_browser_broker() {
    let _serial = serial();
    let (_document, referers) = subresource_referers(
        "<!doctype html><html><head><meta name='referrer' content='no-referrer'></head><body></body></html>",
    );
    assert!(
        referers.iter().all(Option::is_none),
        "the <meta> policy did not reach the browser broker: {referers:?}"
    );
}

/// The control: the same document without a `<meta>` referrer sends the engine
/// default, so the empty header above is a policy at work and not a request
/// that never happened.
#[test]
fn a_document_without_a_meta_referrer_sends_the_default_referrer() {
    let _serial = serial();
    let (document, referers) =
        subresource_referers("<!doctype html><html><body></body></html>");
    assert!(
        !referers.is_empty() && referers.iter().all(|referer| referer.as_deref() == Some(&document)),
        "the default policy must send the document URL ({document}): {referers:?}"
    );
}

/// A top-level link's `rel="noreferrer"` travels with the navigation the
/// embedder receives, and suppresses the `Referer` of the document request it
/// asks the browser to make — while the same link without it sends the current
/// document's URL.
#[test]
fn a_top_level_link_carries_its_policy_to_the_load() {
    let _serial = serial();
    let server = TestServer::bind();
    let port = server.port();
    let document = format!("http://127.0.0.1:{port}/");
    server.route(
        "/",
        "<!doctype html><html><body style='margin:0'>\
         <a rel='noreferrer' href='/noref' style='display:block;width:200px;height:100px'>a</a>\
         <a href='/plain' style='display:block;width:200px;height:100px'>b</a>\
         </body></html>",
    );
    server.route("/noref", "<!doctype html><html><body>noref</body></html>");
    server.route("/plain", "<!doctype html><html><body>plain</body></html>");

    let (engine, page) = remote_page();
    let url = CString::new(document.clone()).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "load failed: {}",
        last_error()
    );

    let mut navigation = SFNavigation {
        url: std::ptr::null(),
        referrer_policy: std::ptr::null(),
        target: std::ptr::null(),
    };

    // The link without `rel` names no policy, so the load sends the document's
    // URL as before.
    assert!(sf_page_click_navigation(page, 10.0, 150.0, &mut navigation));
    assert!(
        navigation.referrer_policy.is_null(),
        "a link without rel named a policy"
    );
    let plain = unsafe { CStr::from_ptr(navigation.url) }
        .to_str()
        .unwrap()
        .to_string();
    assert!(plain.ends_with("/plain"), "unexpected target: {plain}");
    let plain = CString::new(plain).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, plain.as_ptr()).code,
        0,
        "{}",
        last_error()
    );
    assert_eq!(
        server.referers_for("/plain"),
        vec![Some(document.clone())],
        "the default policy must send the document URL"
    );

    // The `rel="noreferrer"` link: the navigation carries its policy, and the
    // document request it governs carries no `Referer`.
    let url = CString::new(document.clone()).unwrap();
    assert_eq!(
        sf_page_load_url(engine, page, url.as_ptr()).code,
        0,
        "{}",
        last_error()
    );
    assert!(sf_page_click_navigation(page, 10.0, 10.0, &mut navigation));
    let policy = unsafe { CStr::from_ptr(navigation.referrer_policy) }
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(policy, "no-referrer");
    let target = unsafe { CStr::from_ptr(navigation.url) }
        .to_str()
        .unwrap()
        .to_string();
    assert!(target.ends_with("/noref"), "unexpected target: {target}");
    let target = CString::new(target).unwrap();
    let policy = CString::new(policy).unwrap();
    assert_eq!(
        sf_page_load_url_with_referrer_policy(engine, page, target.as_ptr(), policy.as_ptr()).code,
        0,
        "{}",
        last_error()
    );
    assert!(
        server.referers_for("/noref").iter().all(Option::is_none),
        "the link's no-referrer policy did not reach the document request: {:?}",
        server.referers_for("/noref")
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}
