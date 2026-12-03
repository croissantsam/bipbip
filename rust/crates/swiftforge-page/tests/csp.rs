//! Content-Security-Policy: a blocked script never runs, and the refusal is
//! reported. Phase-5 subset: `script-src` (with `default-src`), inline and
//! external classic scripts plus modules.

use swiftforge_net::MockFetcher;
use swiftforge_page::{navigate, InteractivePage, Viewport};

fn vp() -> Viewport {
    Viewport {
        width: 400.0,
        height: 300.0,
    }
}

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(html, vp());
    page.set_page_url("https://a.example/page.html".to_string());
    page
}

fn attr(page: &mut InteractivePage, name: &str) -> String {
    page.run_script(&format!("document.body.getAttribute('{name}')"))
        .expect("read attribute")
        .to_string()
}

const INLINE: &str = "<html><body>\
     <script>document.body.setAttribute('data-ran', 'yes')</script>\
     </body></html>";

#[test]
fn an_inline_script_is_blocked_by_script_src_none() {
    let mut page = page(INLINE);
    assert!(page.set_csp("script-src 'none'"), "the policy applies to scripts");
    page.run_inline_scripts();
    assert_eq!(attr(&mut page, "data-ran"), "null", "the script ran anyway");
    let console = page.console_output().join("\n");
    assert!(
        console.contains("CSP: script blocked by script-src (inline)"),
        "the block must be reported: {console}"
    );
}

#[test]
fn an_inline_script_runs_with_unsafe_inline() {
    let mut page = page(INLINE);
    assert!(page.set_csp("script-src 'unsafe-inline'"));
    page.run_inline_scripts();
    assert_eq!(attr(&mut page, "data-ran"), "yes");
}

#[test]
fn a_meta_policy_blocks_inline_scripts() {
    let mut page = page(
        "<html><head>\
         <meta http-equiv='Content-Security-Policy' content=\"script-src 'none'\">\
         </head><body>\
         <script>document.body.setAttribute('data-ran', 'yes')</script>\
         </body></html>",
    );
    page.apply_meta_csp();
    page.run_inline_scripts();
    assert_eq!(attr(&mut page, "data-ran"), "null");
}

#[test]
fn a_policy_without_script_src_or_default_src_is_ignored() {
    let mut page = page(INLINE);
    assert!(
        !page.set_csp("img-src 'none'"),
        "a policy that says nothing about scripts must not restrict them"
    );
    page.run_inline_scripts();
    assert_eq!(attr(&mut page, "data-ran"), "yes");
}

#[test]
fn default_src_is_the_fallback_for_scripts() {
    let mut page = page(INLINE);
    assert!(page.set_csp("default-src 'none'"));
    page.run_inline_scripts();
    assert_eq!(attr(&mut page, "data-ran"), "null");
}

#[test]
fn self_allows_the_documents_own_scripts_and_nothing_else() {
    let mut page = page("<html><body></body></html>");
    page.set_csp("script-src 'self'");
    assert!(
        page.allow_external_script("https://a.example/app.js"),
        "same-origin scripts must load"
    );
    assert!(
        !page.allow_external_script("https://cdn.example/app.js"),
        "a cross-origin script must be refused by 'self'"
    );
}

#[test]
fn a_scheme_source_allows_any_host_on_that_scheme() {
    let mut page = page("<html><body></body></html>");
    page.set_csp("script-src https:");
    assert!(page.allow_external_script("https://cdn.example/app.js"));
    assert!(!page.allow_external_script("http://cdn.example/app.js"));
}

#[test]
fn a_host_source_carries_its_scheme_and_port() {
    let mut page = page("<html><body></body></html>");
    page.set_csp("script-src https://cdn.example:8443");
    assert!(page.allow_external_script("https://cdn.example:8443/app.js"));
    assert!(!page.allow_external_script("https://cdn.example/app.js"));
    assert!(!page.allow_external_script("http://cdn.example:8443/app.js"));
}

#[test]
fn a_wildcard_subdomain_source_matches_subdomains_only() {
    let mut page = page("<html><body></body></html>");
    page.set_csp("script-src *.cdn.example");
    assert!(page.allow_external_script("https://a.cdn.example/app.js"));
    assert!(!page.allow_external_script("https://cdn.example/app.js"));
    assert!(!page.allow_external_script("https://evil-example.com/app.js"));
}

#[test]
fn a_csp_header_blocks_the_page_scripts() {
    let mut fetcher = MockFetcher::new();
    fetcher.route_with_headers(
        "http://site.test/",
        "text/html",
        "<html><body>\
         <script src='/app.js'></script>\
         <script>document.body.setAttribute('data-ran', 'yes')</script>\
         </body></html>",
        &[("Content-Security-Policy", "script-src 'none'")],
    );
    fetcher.route(
        "http://site.test/app.js",
        "text/javascript",
        "document.body.setAttribute('data-ext', 'yes');",
    );

    let (mut page, report) = navigate(&fetcher, "http://site.test/", vp()).unwrap();
    assert_eq!(attr(&mut page, "data-ran"), "null", "inline script ran");
    assert_eq!(attr(&mut page, "data-ext"), "null", "external script ran");
    assert_eq!(report.scripts, 0, "nothing was counted as run");
    let console = page.console_output().join("\n");
    assert!(
        console.contains("CSP: script blocked by script-src (http://site.test/app.js)"),
        "the external block must be reported: {console}"
    );
}

#[test]
fn frame_src_blocks_a_frame_from_a_disallowed_origin() {
    let mut page = page("<html><body></body></html>");
    assert!(page.set_csp("frame-src 'self'"), "the policy covers frames");
    assert!(
        page.allow_frame("https://a.example/frame.html"),
        "the document's own origin is allowed"
    );
    assert!(
        !page.allow_frame("https://other.test/frame.html"),
        "frame-src 'self' must refuse another origin"
    );
    let console = page.console_output().join("\n");
    assert!(
        console.contains("CSP: frame blocked by frame-src (https://other.test/frame.html)"),
        "the refusal must be reported: {console}"
    );
}

#[test]
fn child_src_and_default_src_are_frame_src_fallbacks() {
    for policy in ["child-src 'self'", "default-src 'self'"] {
        let mut page = page("<html><body></body></html>");
        assert!(page.set_csp(policy), "{policy} must apply");
        assert!(
            page.allow_frame("https://a.example/frame.html"),
            "{policy}: same origin"
        );
        assert!(
            !page.allow_frame("https://other.test/frame.html"),
            "{policy} must refuse another origin"
        );
    }
}

#[test]
fn a_policy_that_never_names_frames_leaves_them_alone() {
    let mut page = page("<html><body></body></html>");
    assert!(page.set_csp("script-src 'none'"));
    assert!(
        page.allow_frame("https://other.test/frame.html"),
        "a script-only policy says nothing about frames"
    );
    assert!(page.console_output().is_empty(), "nothing to report");
}

#[test]
fn a_connect_src_policy_reaches_the_documents_fetch() {
    use std::rc::Rc;

    let mut page = page("<html><body></body></html>");
    assert!(page.set_csp("connect-src 'self'"), "the policy covers fetch");
    let mut fetcher = MockFetcher::new();
    fetcher.route("https://api.test/x", "application/json", "{\"ok\":true}");
    page.set_fetcher(Rc::new(fetcher.clone()));
    page.run_script("fetch('https://api.test/x')")
        .expect("the fetch call runs");

    let console = page.console_output().join("\n");
    assert!(
        console.contains("CSP: fetch blocked by connect-src (https://api.test/x)"),
        "the document's policy must reach its script's fetch: {console}"
    );
}

#[test]
fn img_and_style_policies_take_self_and_default_src() {
    use swiftforge_page::csp::SubresourcePolicy;

    let images = SubresourcePolicy::images("img-src 'self'").expect("an image policy");
    assert!(images.allows_url("https://a.example/a.png", "https://a.example/page"));
    assert!(!images.allows_url("https://cdn.test/a.png", "https://a.example/page"));

    let fallback = SubresourcePolicy::styles("default-src 'self'").expect("a style policy");
    assert!(fallback.allows_url("https://a.example/s.css", "https://a.example/page"));
    assert!(!fallback.allows_url("https://cdn.test/s.css", "https://a.example/page"));
    assert_eq!(fallback.directive(), "default-src");
}

#[test]
fn a_data_image_is_blocked_by_img_src_none() {
    let html = "<html><body>\
                <img src='data:image/gif;base64,R0lGODlhAQABAAAAACw='>\
                </body></html>";

    let mut refusing = MockFetcher::new();
    refusing.route_with_headers(
        "http://site.test/",
        "text/html",
        html,
        &[("Content-Security-Policy", "img-src 'none'")],
    );
    let (page, report) = navigate(&refusing, "http://site.test/", vp()).expect("navigate");
    assert_eq!(report.images, 0, "a blocked image was still decoded");
    let console = page.console_output().join("\n");
    assert!(
        console.contains("CSP: image blocked by img-src (data:image/gif"),
        "the block must be reported: {console}"
    );

    // Without the policy the same document decodes its image.
    let mut plain = MockFetcher::new();
    plain.route("http://site.test/", "text/html", html);
    let (_, report) = navigate(&plain, "http://site.test/", vp()).expect("navigate");
    assert_eq!(report.images, 1, "the image should decode without a policy");
}

#[test]
fn an_image_from_a_disallowed_origin_is_not_fetched() {
    let html = "<html><body><img src='/a.png'></body></html>";
    let mut refusing = MockFetcher::new();
    refusing.route_with_headers(
        "http://site.test/",
        "text/html",
        html,
        &[("Content-Security-Policy", "img-src https://cdn.test")],
    );
    refusing.route("http://site.test/a.png", "image/png", "not-a-real-png");
    let (page, report) = navigate(&refusing, "http://site.test/", vp()).expect("navigate");
    assert_eq!(report.images, 0);
    let console = page.console_output().join("\n");
    assert!(
        console.contains("CSP: image blocked by img-src (http://site.test/a.png)"),
        "the block must be reported: {console}"
    );
}

#[test]
fn a_stylesheet_from_a_blocked_source_is_not_applied() {
    let html = "<html><head><link rel='stylesheet' href='/s.css'></head>\
                <body style='margin:0'><div style='width:100px;height:60px'></div></body></html>";

    let mut refusing = MockFetcher::new();
    refusing.route_with_headers(
        "http://site.test/",
        "text/html",
        html,
        &[("Content-Security-Policy", "style-src 'none'")],
    );
    refusing.route(
        "http://site.test/s.css",
        "text/css",
        "div { background-color: #00ff00; }",
    );
    let (page, _) = navigate(&refusing, "http://site.test/", vp()).expect("navigate");
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        [canvas.pixels[0], canvas.pixels[1], canvas.pixels[2]],
        [255, 255, 255],
        "a blocked stylesheet must not style the document"
    );

    let mut plain = MockFetcher::new();
    plain.route("http://site.test/", "text/html", html);
    plain.route(
        "http://site.test/s.css",
        "text/css",
        "div { background-color: #00ff00; }",
    );
    let (page, _) = navigate(&plain, "http://site.test/", vp()).expect("navigate");
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        [canvas.pixels[0], canvas.pixels[1], canvas.pixels[2]],
        [0, 255, 0],
        "without a policy the stylesheet applies"
    );
}

#[test]
fn a_meta_style_src_policy_blocks_a_stylesheet() {
    let html = "<html><head>\
                <meta http-equiv='Content-Security-Policy' content=\"style-src 'none'\">\
                <link rel='stylesheet' href='/s.css'></head>\
                <body style='margin:0'><div style='width:100px;height:60px'></div></body></html>";
    let mut fetcher = MockFetcher::new();
    fetcher.route("http://site.test/", "text/html", html);
    fetcher.route(
        "http://site.test/s.css",
        "text/css",
        "div { background-color: #00ff00; }",
    );
    let (page, _) = navigate(&fetcher, "http://site.test/", vp()).expect("navigate");
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        [canvas.pixels[0], canvas.pixels[1], canvas.pixels[2]],
        [255, 255, 255],
        "a `<meta>` policy must block the stylesheet too"
    );
    let console = page.console_output().join("\n");
    assert!(
        console.contains("CSP: stylesheet blocked by style-src (http://site.test/s.css)"),
        "the block must be reported: {console}"
    );
}

/// Pixel at (2, 2) as RGB, for style tests.
fn corner(page: &InteractivePage) -> [u8; 3] {
    let canvas = page.canvas().expect("canvas");
    [canvas.pixels[0], canvas.pixels[1], canvas.pixels[2]]
}

#[test]
fn a_style_element_needs_unsafe_inline() {
    let html = "<html><head>\
                <style>div { width: 100px; height: 60px; background-color: #00ff00; }</style>\
                </head><body style='margin:0'><div></div></body></html>";

    let mut blocked = MockFetcher::new();
    blocked.route_with_headers(
        "http://site.test/",
        "text/html",
        html,
        &[("Content-Security-Policy", "style-src 'self'")],
    );
    let (page, _) = navigate(&blocked, "http://site.test/", vp()).expect("navigate");
    assert_eq!(
        corner(&page),
        [255, 255, 255],
        "a `<style>` block must not apply without 'unsafe-inline'"
    );
    let console = page.console_output().join("\n");
    assert!(
        console.contains("CSP: style element blocked by style-src (missing 'unsafe-inline')"),
        "the block must be reported: {console}"
    );

    let mut allowed = MockFetcher::new();
    allowed.route_with_headers(
        "http://site.test/",
        "text/html",
        html,
        &[("Content-Security-Policy", "style-src 'self' 'unsafe-inline'")],
    );
    let (page, _) = navigate(&allowed, "http://site.test/", vp()).expect("navigate");
    assert_eq!(corner(&page), [0, 255, 0], "'unsafe-inline' must allow it");
}

#[test]
fn a_style_attribute_needs_unsafe_inline() {
    let html = "<html><body style='margin:0'>\
                <div style='width:100px;height:60px;background-color:#00ff00'></div>\
                </body></html>";

    let mut blocked = MockFetcher::new();
    blocked.route_with_headers(
        "http://site.test/",
        "text/html",
        html,
        &[("Content-Security-Policy", "style-src 'none'")],
    );
    let (page, _) = navigate(&blocked, "http://site.test/", vp()).expect("navigate");
    assert_eq!(
        corner(&page),
        [255, 255, 255],
        "a `style` attribute must not apply under style-src 'none'"
    );

    let mut allowed = MockFetcher::new();
    allowed.route_with_headers(
        "http://site.test/",
        "text/html",
        html,
        &[("Content-Security-Policy", "style-src 'none' 'unsafe-inline'")],
    );
    let (page, _) = navigate(&allowed, "http://site.test/", vp()).expect("navigate");
    assert_eq!(corner(&page), [0, 255, 0], "'unsafe-inline' must allow it");
}

#[test]
fn without_a_style_policy_inline_styles_apply() {
    let html = "<html><body style='margin:0'>\
                <div style='width:100px;height:60px;background-color:#00ff00'></div>\
                </body></html>";
    let mut fetcher = MockFetcher::new();
    fetcher.route("http://site.test/", "text/html", html);
    let (page, _) = navigate(&fetcher, "http://site.test/", vp()).expect("navigate");
    assert_eq!(corner(&page), [0, 255, 0]);
}
