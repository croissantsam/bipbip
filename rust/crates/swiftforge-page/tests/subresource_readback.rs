//! Cross-origin subresources: a script, a stylesheet and an image load without
//! CORS, as on the web. What must not exist is a way for page script to read
//! their bytes back — `fetch` is the only read path, and it is CORS-checked.

use swiftforge_net::MockFetcher;
use swiftforge_page::{navigate, InteractivePage, Viewport};

fn vp() -> Viewport {
    Viewport {
        width: 400.0,
        height: 300.0,
    }
}

/// A page on `site.test` whose stylesheet and script live on `other.test`.
fn cross_origin_page() -> (InteractivePage, usize) {
    let mut fetcher = MockFetcher::new();
    fetcher.route(
        "http://site.test/",
        "text/html",
        "<html><head>\
         <link rel='stylesheet' href='http://other.test/s.css'></head>\
         <body style='margin:0'><div style='width:100px;height:60px'></div>\
         <script src='http://other.test/x.js'></script>\
         <script>\
         document.body.setAttribute('data-style-sheets', typeof document.styleSheets);\
         document.body.setAttribute('data-canvas', typeof HTMLCanvasElement);\
         document.body.setAttribute('data-context', typeof CanvasRenderingContext2D);\
         document.body.setAttribute('data-rules', String('cssRules' in new CSSStyleSheet()));\
         var s = document.querySelector('script');\
         document.body.setAttribute('data-script-text', String(s.textContent));\
         </script>\
         </body></html>",
    );
    fetcher.route(
        "http://other.test/s.css",
        "text/css",
        "div { background-color: #00ff00; }",
    );
    fetcher.route(
        "http://other.test/x.js",
        "text/javascript",
        "document.body.setAttribute('data-ran', 'yes');",
    );
    let (page, report) = navigate(&fetcher, "http://site.test/", vp()).expect("navigate");
    (page, report.scripts)
}

fn attr(page: &mut InteractivePage, name: &str) -> String {
    page.run_script(&format!("document.body.getAttribute('{name}')"))
        .expect("read attribute")
        .to_string()
}

#[test]
fn cross_origin_subresources_load_without_cors() {
    let (mut page, scripts) = cross_origin_page();

    assert_eq!(
        attr(&mut page, "data-ran"),
        "yes",
        "a cross-origin script loads and runs, as on the web"
    );
    assert_eq!(scripts, 2, "both the external and the inline script ran");

    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        [canvas.pixels[0], canvas.pixels[1], canvas.pixels[2]],
        [0, 255, 0],
        "a cross-origin stylesheet applies, as on the web"
    );
    assert!(
        !page
            .console_output()
            .iter()
            .any(|line| line.contains("CORS")),
        "no CORS refusal for a plain subresource: {:?}",
        page.console_output()
    );
}

#[test]
fn page_script_cannot_read_a_cross_origin_subresource() {
    let (mut page, _) = cross_origin_page();

    // No CSSOM list, no rules: a cross-origin sheet's text is not readable.
    assert_eq!(attr(&mut page, "data-style-sheets"), "undefined");
    assert_eq!(attr(&mut page, "data-rules"), "false");

    // No script-visible canvas, so no pixel read-back of a cross-origin image.
    assert_eq!(attr(&mut page, "data-canvas"), "undefined");
    assert_eq!(attr(&mut page, "data-context"), "undefined");

    // The element holds the markup, never the fetched body.
    assert_eq!(attr(&mut page, "data-script-text"), "");
}
