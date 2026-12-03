//! Mixed content: an `https` document may not load `http` subresources.

use std::rc::Rc;

use swiftforge_net::MockFetcher;
use swiftforge_page::{navigate, InteractivePage, Viewport};

fn vp() -> Viewport {
    Viewport {
        width: 400.0,
        height: 300.0,
    }
}

fn attr(page: &mut InteractivePage, name: &str) -> String {
    page.run_script(&format!("document.body.getAttribute('{name}')"))
        .expect("read attribute")
        .to_string()
}

#[test]
fn an_http_script_is_not_fetched_by_an_https_document() {
    let mut fetcher = MockFetcher::new();
    fetcher.route(
        "https://site.test/",
        "text/html",
        "<html><body>\
         <script src='http://cdn.test/a.js'></script>\
         </body></html>",
    );
    fetcher.route(
        "http://cdn.test/a.js",
        "text/javascript",
        "document.body.setAttribute('data-ran', 'yes');",
    );

    let (mut page, report) = navigate(&fetcher, "https://site.test/", vp()).expect("navigate");
    assert_eq!(report.scripts, 0, "a mixed-content script must not run");
    assert_eq!(attr(&mut page, "data-ran"), "null");
    let console = page.console_output().join("\n");
    assert!(
        console.contains("Mixed content: blocked http://cdn.test/a.js"),
        "the block must be reported: {console}"
    );
}

#[test]
fn an_http_stylesheet_is_not_applied() {
    let mut fetcher = MockFetcher::new();
    fetcher.route(
        "https://site.test/",
        "text/html",
        "<html><head><link rel='stylesheet' href='http://cdn.test/s.css'></head>\
         <body style='margin:0'><div style='width:100px;height:60px'></div></body></html>",
    );
    fetcher.route(
        "http://cdn.test/s.css",
        "text/css",
        "div { background-color: #00ff00; }",
    );

    let (page, _) = navigate(&fetcher, "https://site.test/", vp()).expect("navigate");
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        [canvas.pixels[0], canvas.pixels[1], canvas.pixels[2]],
        [255, 255, 255],
        "a mixed-content stylesheet must not style the document"
    );
    let console = page.console_output().join("\n");
    assert!(
        console.contains("Mixed content: blocked http://cdn.test/s.css"),
        "the block must be reported: {console}"
    );
}

#[test]
fn an_http_image_is_not_fetched() {
    let mut fetcher = MockFetcher::new();
    fetcher.route(
        "https://site.test/",
        "text/html",
        "<html><body><img src='http://cdn.test/a.png'></body></html>",
    );
    fetcher.route("http://cdn.test/a.png", "image/png", "not-a-real-png");

    let (page, report) = navigate(&fetcher, "https://site.test/", vp()).expect("navigate");
    assert_eq!(report.images, 0, "a mixed-content image must not be fetched");
    let console = page.console_output().join("\n");
    assert!(
        console.contains("Mixed content: blocked http://cdn.test/a.png"),
        "the block must be reported: {console}"
    );
}

#[test]
fn an_http_frame_is_not_created() {
    let mut fetcher = MockFetcher::new();
    fetcher.route(
        "https://site.test/",
        "text/html",
        "<html><body style='margin:0'>\
         <iframe src='http://other.test/f.html' width='100' height='60'></iframe>\
         </body></html>",
    );
    fetcher.route(
        "http://other.test/f.html",
        "text/html",
        "<html><body style='margin:0'>\
         <div style='width:100px;height:60px;background-color:#00ff00'></div>\
         </body></html>",
    );

    let mut page = {
        let (page, _) = navigate(&fetcher, "https://site.test/", vp()).expect("navigate");
        page
    };
    page.set_isolate_cross_site_frames(false);
    page.set_fetcher(Rc::new(fetcher.clone()));
    page.render();
    assert_eq!(page.frame_count(), 0, "a mixed-content frame was created");
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        [canvas.pixels[0], canvas.pixels[1], canvas.pixels[2]],
        [255, 255, 255]
    );
    let console = page.console_output().join("\n");
    assert!(
        console.contains("Mixed content: blocked http://other.test/f.html"),
        "the block must be reported: {console}"
    );
}

#[test]
fn an_https_subresource_of_an_https_document_is_fine() {
    let mut fetcher = MockFetcher::new();
    fetcher.route(
        "https://site.test/",
        "text/html",
        "<html><body><script src='https://cdn.test/a.js'></script></body></html>",
    );
    fetcher.route(
        "https://cdn.test/a.js",
        "text/javascript",
        "document.body.setAttribute('data-ran', 'yes');",
    );

    let (mut page, report) = navigate(&fetcher, "https://site.test/", vp()).expect("navigate");
    assert_eq!(report.scripts, 1, "an https script must run");
    assert_eq!(attr(&mut page, "data-ran"), "yes");
    assert!(
        !page.console_output().join("\n").contains("Mixed content"),
        "nothing to report"
    );
}
