//! Navigation tests using the offline MockFetcher.

use swiftforge_net::MockFetcher;
use swiftforge_page::{navigate, Viewport};

fn vp() -> Viewport {
    Viewport {
        width: 800.0,
        height: 600.0,
    }
}

#[test]
fn loads_html_and_renders() {
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body><p>hello</p></body></html>",
    );
    let (page, report) = navigate(&f, "http://site.test/", vp()).unwrap();
    assert_eq!(report.final_url, "http://site.test/");
    assert!(page.node_count() > 1);
    assert!(page.canvas().is_some());
}

#[test]
fn loads_linked_stylesheet() {
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><head><link rel='stylesheet' href='/style.css'></head><body><p>x</p></body></html>",
    );
    f.route("http://site.test/style.css", "text/css", "p { color: #ff0000; }");
    let (_page, report) = navigate(&f, "http://site.test/", vp()).unwrap();
    assert_eq!(report.stylesheets, 1);
    assert!(report.failed.is_empty());
}

#[test]
fn runs_external_script() {
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body><div id='a'>old</div><script src='/app.js'></script></body></html>",
    );
    f.route(
        "http://site.test/app.js",
        "application/javascript",
        "document.getElementById('a').textContent = 'changed';",
    );
    let (mut page, report) = navigate(&f, "http://site.test/", vp()).unwrap();
    assert_eq!(report.scripts, 1);
    // Verify the DOM mutation took effect.
    let out = page.eval_for_test("document.getElementById('a').textContent");
    assert_eq!(out, "changed");
}

#[test]
fn follows_redirect_to_final_url() {
    let mut f = MockFetcher::new();
    f.redirect("http://site.test/start", "http://site.test/home");
    f.route("http://site.test/home", "text/html", "<p>home</p>");
    let (_page, report) = navigate(&f, "http://site.test/start", vp()).unwrap();
    assert_eq!(report.final_url, "http://site.test/home");
}

#[test]
fn counts_images() {
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body><img src='/a.png'><img src='/b.png'></body></html>",
    );
    f.route("http://site.test/a.png", "image/png", "PNGDATA");
    f.route("http://site.test/b.png", "image/png", "PNGDATA");
    let (_page, report) = navigate(&f, "http://site.test/", vp()).unwrap();
    assert_eq!(report.images, 2);
}

#[test]
fn non_html_is_error() {
    let mut f = MockFetcher::new();
    f.route("http://site.test/data", "application/json", "{}");
    assert!(navigate(&f, "http://site.test/data", vp()).is_err());
}
#[test]
fn a_script_assignment_to_location_asks_for_a_navigation() {
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/page.html",
        "text/html",
        "<html><body><script>location.href = '/next.html'</script></body></html>",
    );
    let (mut page, _) = navigate(&f, "http://site.test/page.html", vp()).unwrap();
    assert_eq!(
        page.take_navigation().map(|n| n.url).as_deref(),
        Some("http://site.test/next.html"),
        "the page must report the URL its script assigned"
    );
}
