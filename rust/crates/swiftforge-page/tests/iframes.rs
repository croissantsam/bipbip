//! `<iframe>`: a box, a nested document, and pixels inside that box.
//!
//! Frames are laid out at their box size, so their canvas clips their content
//! by construction. The nested document is fetched through the page's fetcher —
//! in the renderer process that is the browser, so these tests use MockFetcher
//! (and `srcdoc`, which needs no fetcher at all).

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_net::{FetchError, Fetcher, MockFetcher, RedirectPolicy, Response};
use swiftforge_page::{InteractivePage, Viewport};
use swiftforge_render::Canvas;

fn viewport() -> Viewport {
    Viewport {
        width: 400.0,
        height: 300.0,
    }
}

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(html, viewport());
    page.set_page_url("https://site.test/".to_string());
    page
}

fn count(canvas: &Canvas, colour: [u8; 3]) -> usize {
    canvas
        .pixels
        .chunks_exact(4)
        .filter(|p| p[0] == colour[0] && p[1] == colour[1] && p[2] == colour[2])
        .count()
}

fn pixel(canvas: &Canvas, x: usize, y: usize) -> [u8; 4] {
    let i = (y * canvas.width + x) * 4;
    [
        canvas.pixels[i],
        canvas.pixels[i + 1],
        canvas.pixels[i + 2],
        canvas.pixels[i + 3],
    ]
}

/// A nested document that paints one box of `width` x `height` in `colour`.
fn doc_with_box(width: u32, height: u32, colour: &str) -> String {
    format!(
        "<html><body style=\"margin:0\">\
         <div style=\"width:{width}px;height:{height}px;background-color:{colour}\"></div>\
         </body></html>"
    )
}

#[test]
fn a_frame_document_paints_inside_its_box() {
    let mut page = page(
        "<html><body style=\"margin:0\">\
         <iframe width=\"100\" height=\"80\" srcdoc=\"\
         &lt;html&gt;&lt;body style='margin:0'&gt;\
         &lt;div style='width:100px;height:80px;background-color:#00ff00'&gt;&lt;/div&gt;\
         &lt;/body&gt;&lt;/html&gt;\"></iframe>\
         </body></html>",
    );
    page.render();

    assert_eq!(page.frame_count(), 1, "the iframe did not get a document");
    let canvas = page.canvas().expect("canvas");
    let green = count(canvas, [0, 255, 0]);
    assert!(
        green > 7000,
        "the frame's document should paint 100x80 green, got {green} px"
    );
    // Inside the box is the frame's document; outside it the parent is
    // untouched, so the frame content was clipped to its box.
    assert_eq!(pixel(canvas, 50, 40), [0, 255, 0, 255]);
    assert_eq!(pixel(canvas, 200, 40), [255, 255, 255, 255]);
    assert_eq!(pixel(canvas, 50, 120), [255, 255, 255, 255]);
}

#[test]
fn an_iframe_without_size_uses_the_html_default_300x150() {
    let mut page = page(
        "<html><body style=\"margin:0\"><iframe srcdoc=\"\
         &lt;div style='width:300px;height:150px;background-color:#00ff00'&gt;&lt;/div&gt;\
         \"></iframe></body></html>",
    );
    page.render();
    let canvas = page.canvas().expect("canvas");
    let green = count(canvas, [0, 255, 0]);
    assert!(
        (40_000..=45_000).contains(&green),
        "expected roughly 300x150 green pixels, got {green}"
    );
}

#[test]
fn a_cross_site_frame_is_reported_and_not_rendered_here() {
    let html = "<html><body style='margin:0'>\
                <iframe src='https://other.test/f.html' width='100' height='60'></iframe>\
                </body></html>";

    // By default the frame is this page's document, fetched and rendered here.
    let mut fetcher = MockFetcher::new();
    fetcher.route(
        "https://other.test/f.html",
        "text/html",
        &doc_with_box(100, 60, "#00ff00"),
    );
    let mut in_process = page(html);
    in_process.set_fetcher(Rc::new(fetcher));
    in_process.render();
    assert_eq!(in_process.frame_count(), 1);
    assert!(in_process.isolated_frames().is_empty());

    // With isolation on, the document is not fetched here at all and the box is
    // reported for another process to draw.
    let mut isolated = page(html);
    isolated.set_isolate_cross_site_frames(true);
    isolated.set_fetcher(Rc::new(MockFetcher::new()));
    isolated.render();
    assert_eq!(
        isolated.frame_count(),
        0,
        "a cross-site frame is not rendered here"
    );
    let boxes = isolated.isolated_frames();
    assert_eq!(boxes.len(), 1);
    assert_eq!(boxes[0].url, "https://other.test/f.html");
    assert_eq!((boxes[0].x, boxes[0].y), (0.0, 0.0));
    assert_eq!((boxes[0].width, boxes[0].height), (100.0, 60.0));
    let canvas = isolated.canvas().expect("canvas");
    assert_eq!(pixel(canvas, 50, 30), [255, 255, 255, 255]);
}

#[test]
fn a_srcdoc_frame_stays_here_even_when_isolation_is_on() {
    let mut page = page(
        "<html><body style=\"margin:0\"><iframe width=\"100\" height=\"50\" srcdoc=\"\
         &lt;body style='margin:0'&gt;&lt;div style='width:100px;height:50px;background-color:#00ff00'&gt;&lt;/div&gt;&lt;/body&gt;\
         \"></iframe></body></html>",
    );
    page.set_isolate_cross_site_frames(true);
    page.render();

    assert_eq!(page.frame_count(), 1, "srcdoc has no site to isolate");
    assert!(page.isolated_frames().is_empty());
    let canvas = page.canvas().expect("canvas");
    assert!(count(canvas, [0, 255, 0]) > 4000);
}

#[test]
fn a_frame_that_cannot_be_fetched_leaves_the_box_blank() {
    let mut page = page(
        "<html><body style=\"margin:0\">\
         <iframe src=\"/missing.html\" width=\"50\" height=\"40\"></iframe>\
         </body></html>",
    );
    page.set_fetcher(Rc::new(MockFetcher::new()));
    page.render();

    assert_eq!(page.frame_count(), 0, "a failed frame must not be kept");
    let canvas = page.canvas().expect("the parent still renders");
    assert_eq!(pixel(canvas, 10, 10), [255, 255, 255, 255]);
}

#[test]
fn a_frame_that_embeds_itself_stops_at_the_depth_limit() {
    let mut fetcher = MockFetcher::new();
    fetcher.route(
        "https://site.test/loop.html",
        "text/html",
        "<html><body style='margin:0'>\
         <div style='width:10px;height:10px;background-color:#00ff00'></div>\
         <iframe src='/loop.html' width='10' height='10'></iframe></body></html>",
    );

    let mut page = page(
        "<html><body style=\"margin:0\">\
         <iframe src=\"/loop.html\" width=\"200\" height=\"150\"></iframe>\
         </body></html>",
    );
    page.set_fetcher(Rc::new(fetcher));
    page.render();

    // The chain terminates (it does not hang or recurse forever).
    let mut depth = 0;
    let mut frame = page.first_frame();
    while let Some(page) = frame {
        depth += 1;
        frame = page.first_frame();
    }
    assert!(
        (1..=4).contains(&depth),
        "self-embedding frames stopped after {depth} levels"
    );
}

#[test]
fn a_frame_document_is_fetched_through_the_page_fetcher() {
    let mut fetcher = MockFetcher::new();
    fetcher.route(
        "https://site.test/frame.html",
        "text/html",
        &doc_with_box(120, 60, "#0000ff"),
    );

    let mut page = page(
        "<html><body style=\"margin:0\">\
         <iframe src=\"/frame.html\" width=\"120\" height=\"60\"></iframe>\
         </body></html>",
    );
    page.set_fetcher(Rc::new(fetcher));
    page.render();

    assert_eq!(page.frame_count(), 1, "the frame document was not loaded");
    let canvas = page.canvas().expect("canvas");
    let blue = count(canvas, [0, 0, 255]);
    assert!(
        blue > 6000,
        "the fetched frame document should paint blue, got {blue} px"
    );
}

#[test]
fn a_frame_repaints_when_its_document_changes() {
    let mut page = page(
        "<html><body style=\"margin:0\"><iframe width=\"100\" height=\"50\" srcdoc=\"\
         &lt;body style='margin:0'&gt;&lt;div id='b' style='width:100px;height:50px;background-color:#ff0000'&gt;&lt;/div&gt;&lt;/body&gt;\
         \"></iframe></body></html>",
    );
    page.render();
    let canvas = page.canvas().expect("canvas");
    assert!(count(canvas, [255, 0, 0]) > 4000, "the frame starts red");

    let node = page.first_frame_node().expect("a frame node");
    page.frame_document_mut(node)
        .expect("a frame document")
        .eval_for_test("document.getElementById('b').style.backgroundColor = '#00ff00'");
    page.render();

    let canvas = page.canvas().expect("canvas");
    let green = count(canvas, [0, 255, 0]);
    assert!(
        green > 4000,
        "a change inside the frame did not reach the parent's pixels: {green} green px"
    );
    assert_eq!(count(canvas, [255, 0, 0]), 0, "the old frame colour survived");
}

#[test]
fn a_click_inside_a_frame_is_delivered_to_the_frame() {
    let mut page = page(
        "<html><body style=\"margin:0\"><iframe width=\"100\" height=\"50\" srcdoc=\"\
         &lt;body style='margin:0'&gt;&lt;div id='b' style='width:100px;height:50px;background-color:#ff0000'&gt;&lt;/div&gt;\
         &lt;script&gt;document.getElementById('b').addEventListener('click', function () {\
         document.getElementById('b').style.backgroundColor = '#00ff00'; });&lt;/script&gt;\
         &lt;/body&gt;\"></iframe></body></html>",
    );
    page.render();

    // The click lands in the frame box; it belongs to the frame's document and
    // must not navigate the top document.
    assert_eq!(page.click_at(20.0, 20.0), None);
    page.render();

    let canvas = page.canvas().expect("canvas");
    let green = count(canvas, [0, 255, 0]);
    assert!(
        green > 4000,
        "the frame's click handler did not run: {green} green px"
    );
}

#[test]
fn a_link_inside_a_frame_navigates_the_frame_not_the_top_document() {
    let mut fetcher = MockFetcher::new();
    fetcher.route(
        "https://site.test/frame.html",
        "text/html",
        "<html><body style='margin:0'>\
         <a href='/next.html' style='display:block;width:120px;height:40px'>go</a>\
         </body></html>",
    );
    fetcher.route(
        "https://site.test/next.html",
        "text/html",
        &doc_with_box(200, 100, "#00ff00"),
    );

    let mut page = page(
        "<html><body style=\"margin:0\">\
         <iframe src=\"/frame.html\" width=\"200\" height=\"100\"></iframe>\
         </body></html>",
    );
    page.set_fetcher(Rc::new(fetcher));
    page.render();
    let node = page.first_frame_node().expect("a frame node");
    assert_eq!(page.frame_url(node), Some("https://site.test/frame.html"));

    // A link click inside the frame navigates the frame; the top document does
    // not navigate (so `click_at` reports no top-level URL).
    assert_eq!(page.click_at(10.0, 10.0), None);
    assert_eq!(
        page.frame_url(node),
        Some("https://site.test/next.html"),
        "the frame did not follow its own link"
    );

    page.render();
    let canvas = page.canvas().expect("canvas");
    let green = count(canvas, [0, 255, 0]);
    assert!(
        green > 15_000,
        "the frame's new document did not paint: {green} green px"
    );
}

#[test]
fn a_frame_runs_its_own_scripts() {
    let mut page = page(
        "<html><body style=\"margin:0\"><iframe width=\"80\" height=\"40\" srcdoc=\"\
         &lt;body style='margin:0'&gt;&lt;div id='b' style='width:80px;height:40px'&gt;&lt;/div&gt;\
         &lt;script&gt;document.getElementById('b').style.backgroundColor = '#00ff00';&lt;/script&gt;\
         &lt;/body&gt;\"></iframe></body></html>",
    );
    page.render();
    let canvas = page.canvas().expect("canvas");
    let green = count(canvas, [0, 255, 0]);
    assert!(
        green > 2500,
        "the frame's inline script should have painted 80x40 green, got {green} px"
    );
}

/// A fetcher that records every request, so a test can tell a cached frame
/// from one fetched again.
struct Recording {
    inner: MockFetcher,
    seen: Rc<RefCell<Vec<String>>>,
}

impl Fetcher for Recording {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.seen.borrow_mut().push(url.to_string());
        self.inner.fetch(url, policy)
    }
}

#[test]
fn a_frame_document_is_fetched_once_not_on_every_render() {
    let seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let mut inner = MockFetcher::new();
    inner.route(
        "https://site.test/frame.html",
        "text/html",
        &doc_with_box(60, 40, "#00ff00"),
    );
    let fetcher = Recording {
        inner,
        seen: seen.clone(),
    };

    let mut page = page(
        "<html><body style=\"margin:0\">\
         <iframe src=\"/frame.html\" width=\"60\" height=\"40\"></iframe>\
         </body></html>",
    );
    page.set_fetcher(Rc::new(fetcher));
    page.render();
    page.render();
    page.render();

    let seen = seen.borrow();
    let frame_fetches = seen
        .iter()
        .filter(|url| url.as_str() == "https://site.test/frame.html")
        .count();
    assert_eq!(
        frame_fetches, 1,
        "the frame document was fetched {frame_fetches} times: {seen:?}"
    );
}

#[test]
fn a_frame_that_refuses_its_ancestor_is_not_created() {
    let html = "<html><body style='margin:0'>\
                <iframe src='/frame.html' width='100' height='60'></iframe>\
                </body></html>";

    let mut fetcher = MockFetcher::new();
    fetcher.route_with_headers(
        "https://site.test/frame.html",
        "text/html",
        &doc_with_box(100, 60, "#00ff00"),
        &[("Content-Security-Policy", "frame-ancestors 'none'")],
    );
    let mut refusing = page(html);
    refusing.set_fetcher(Rc::new(fetcher.clone()));
    refusing.render();

    assert_eq!(
        refusing.frame_count(),
        0,
        "a document refusing its ancestor must not get a document here"
    );
    let canvas = refusing.canvas().expect("canvas");
    assert_eq!(
        pixel(canvas, 50, 30),
        [255, 255, 255, 255],
        "the refused frame painted anyway"
    );
    let console = refusing.console_output().join("\n");
    assert!(
        console.contains("frame https://site.test/frame.html: refused to be framed"),
        "the refusal must be reported: {console}"
    );

    // The same document without the header is framed normally: the policy, not
    // something else, is what stopped it.
    let mut allowing = MockFetcher::new();
    allowing.route(
        "https://site.test/frame.html",
        "text/html",
        &doc_with_box(100, 60, "#00ff00"),
    );
    let mut framed = page(html);
    framed.set_fetcher(Rc::new(allowing.clone()));
    framed.render();
    assert_eq!(framed.frame_count(), 1);
    assert_eq!(pixel(framed.canvas().expect("canvas"), 50, 30), [0, 255, 0, 255]);
}

#[test]
fn an_isolated_frame_from_a_blocked_source_is_not_reported() {
    let html = "<html><body style='margin:0'>\
                <iframe src='https://other.test/f.html' width='100' height='60'></iframe>\
                </body></html>";
    let mut fetcher = MockFetcher::new();
    fetcher.route(
        "https://other.test/f.html",
        "text/html",
        &doc_with_box(100, 60, "#00ff00"),
    );
    let mut page = page(html);
    page.set_isolate_cross_site_frames(true);
    page.set_csp("frame-src 'self'");
    page.set_fetcher(Rc::new(fetcher.clone()));
    page.render();

    assert!(
        page.isolated_frames().is_empty(),
        "a frame from a blocked source must not be handed to the browser"
    );
    let canvas = page.canvas().expect("canvas");
    assert_eq!(pixel(canvas, 50, 30), [255, 255, 255, 255]);
    let console = page.console_output().join("\n");
    assert!(
        console.contains("CSP: frame blocked by frame-src (https://other.test/f.html)"),
        "the refusal must be reported: {console}"
    );
}

#[test]
fn a_local_frame_from_a_blocked_source_is_not_created() {
    let html = "<html><body style='margin:0'>\
                <iframe src='/frame.html' width='100' height='60'></iframe>\
                </body></html>";
    let mut fetcher = MockFetcher::new();
    fetcher.route(
        "https://site.test/frame.html",
        "text/html",
        &doc_with_box(100, 60, "#00ff00"),
    );
    let mut page = self::page(html);
    page.set_csp("frame-src 'none'");
    page.set_fetcher(Rc::new(fetcher.clone()));
    page.render();

    assert_eq!(page.frame_count(), 0, "the frame got a document anyway");
    assert_eq!(
        pixel(page.canvas().expect("canvas"), 50, 30),
        [255, 255, 255, 255]
    );
}

#[test]
fn a_nested_frame_must_be_allowed_by_every_ancestor() {
    // The tab frames b.test, which frames c.test — all rendered in this page.
    let html = "<html><body style='margin:0'>\
                <iframe src='https://b.test/b.html' width='100' height='60'></iframe>\
                </body></html>";
    let nested = "<html><body style='margin:0'>\
                  <iframe src='https://c.test/c.html' width='100' height='60'></iframe>\
                  </body></html>";

    let mut blocked = MockFetcher::new();
    blocked.route("https://b.test/b.html", "text/html", nested);
    blocked.route_with_headers(
        "https://c.test/c.html",
        "text/html",
        &doc_with_box(100, 60, "#00ff00"),
        &[("Content-Security-Policy", "frame-ancestors https://b.test")],
    );
    let mut page = self::page(html);
    page.set_isolate_cross_site_frames(false);
    page.set_fetcher(Rc::new(blocked.clone()));
    page.render();
    assert_eq!(
        pixel(page.canvas().expect("canvas"), 50, 30),
        [255, 255, 255, 255],
        "the grandparent was not listed, so the frame must be refused"
    );

    // Listing both ancestors is what a two-level embedding needs.
    let mut allowed = MockFetcher::new();
    allowed.route("https://b.test/b.html", "text/html", nested);
    allowed.route_with_headers(
        "https://c.test/c.html",
        "text/html",
        &doc_with_box(100, 60, "#00ff00"),
        &[(
            "Content-Security-Policy",
            "frame-ancestors https://b.test https://site.test",
        )],
    );
    let mut page = self::page(html);
    page.set_isolate_cross_site_frames(false);
    page.set_fetcher(Rc::new(allowed.clone()));
    page.render();
    assert_eq!(
        pixel(page.canvas().expect("canvas"), 50, 30),
        [0, 255, 0, 255],
        "with both ancestors listed the frame renders"
    );
}

/// `iframe.src = url` from a script is how Speedometer 3.1 starts the suite it
/// runs. The property reflects the attribute layout reads, so the frame document
/// is fetched and painted; when it only landed on the JS wrapper the frame
/// stayed an empty white box.
#[test]
fn a_script_set_iframe_src_loads_its_document() {
    let mut mock = MockFetcher::new();
    mock.route(
        "https://site.test/frame.html",
        "text/html",
        "<html><body style=\"margin:0\"><div \
         style=\"width:100px;height:80px;background-color:#00ff00\"></div></body></html>",
    );
    let mut page = page(
        "<html><body style=\"margin:0\"><script>\
         let f = document.createElement('iframe'); \
         f.style.width = '100px'; f.style.height = '80px'; \
         f.src = '/frame.html'; \
         document.body.appendChild(f);</script></body></html>",
    );
    page.set_fetcher(Rc::new(mock));
    // The document's own script creates the frame; a plain test page does not
    // run its scripts, so this is the load step that does.
    page.run_inline_scripts();
    page.render();

    assert_eq!(page.frame_count(), 1, "the script-set src did not load a frame");
    assert_eq!(
        page.eval_for_test("document.querySelector('iframe').getAttribute('src')"),
        "/frame.html",
        "`iframe.src = …` must reflect the attribute, as a browser does"
    );
    let green = count(page.canvas().expect("canvas"), [0, 255, 0]);
    assert!(
        green > 7000,
        "the frame's document should paint 100x80 green, got {green} px"
    );
}

/// The frame document the page's own scripts read (`iframe.contentDocument`)
/// loads through the page's fetcher, not the local mirror. Speedometer 3.1's
/// runner looks for the suite element there: with an empty document it waited
/// for an element that never came and the first suite never started.
#[test]
fn the_frame_a_script_reads_through_content_document_loads_from_the_fetcher() {
    let mut mock = MockFetcher::new();
    mock.route(
        "https://site.test/frame.html",
        "text/html",
        "<html><body><p id='suite'>ready</p></body></html>",
    );
    let mut page = page(
        "<html><body><iframe id='f'></iframe><script>\
         document.getElementById('f').src = '/frame.html';</script></body></html>",
    );
    page.set_fetcher(Rc::new(mock));
    page.run_inline_scripts();

    assert_eq!(
        page.eval_for_test(
            "document.getElementById('f').contentDocument.body.textContent.trim()"
        ),
        "ready",
        "the document the page scripts see must be the fetched one"
    );
}

/// `frame.onload = …` runs when the frame document loads, and again when the
/// same `src` is set a second time. A browser fires the event on every load, and
/// Speedometer's runner sets a fresh `onload` per iteration: when it never heard
/// the second load the run stopped after the first iteration.
#[test]
fn an_iframe_onload_handler_runs_on_every_load() {
    let mut mock = MockFetcher::new();
    mock.route(
        "https://site.test/frame.html",
        "text/html",
        "<html><body><p>frame</p></body></html>",
    );
    let mut page = page(
        "<html><body><iframe id='f'></iframe><script>\
         globalThis.__loads = 0; \
         let f = document.getElementById('f'); \
         f.onload = () => { globalThis.__loads = globalThis.__loads + 1; }; \
         f.src = '/frame.html'; \
         f.src = '/frame.html';</script></body></html>",
    );
    page.set_fetcher(Rc::new(mock));
    page.run_inline_scripts();

    assert_eq!(
        page.eval_for_test("String(globalThis.__loads)"),
        "2",
        "each load of the frame must fire its `load` event"
    );
}

/// A link followed inside a frame replaces that frame's document, and the new
/// document reuses every node id of the old one. The old document's
/// `MutationObserver` must not see the new document's changes: its callback
/// belongs to a document that is gone, and running it throws inside the
/// library's own observer flush (Speedometer batch, 2026-12-10).
#[test]
fn a_frame_navigation_does_not_fire_the_observer_of_the_replaced_document() {
    let mut page = page(
        "<html><body style='margin:0'><iframe width='200' height='100' srcdoc=\"\
         &lt;div id='x'&gt;&lt;/div&gt;&lt;div id='mark'&gt;&lt;/div&gt;\"></iframe></body></html>",
    );
    page.render();
    let node = page.first_frame_node().expect("a rendered frame");

    let frame = page.frame_document_mut(node).expect("frame page");
    assert_eq!(
        frame.eval_for_test(
            "var mo = new MutationObserver(function () {\
               document.getElementById('mark').setAttribute('data-fired', 'yes');\
             });\
             mo.observe(document.getElementById('x'), { childList: true, subtree: true });\
             'observed'"
        ),
        "observed"
    );

    // The frame navigates: a new document under the same iframe node, built the
    // way `navigate_frame` builds one.
    let replacement = InteractivePage::new_frame(
        "<div id='x'></div><div id='mark'></div>",
        viewport(),
    );
    *page.frame_document_mut(node).expect("frame page") = replacement;

    let frame = page.frame_document_mut(node).expect("frame page");
    assert_eq!(
        frame.eval_for_test(
            "var own = new MutationObserver(function () {\
               document.getElementById('mark').setAttribute('data-own', 'yes');\
             });\
             own.observe(document.getElementById('x'), { childList: true, subtree: true });\
             document.getElementById('x').appendChild(document.createElement('span'));\
             'mutated'"
        ),
        "mutated"
    );

    let dom = frame.dom();
    let d = dom.borrow();
    let root = d.root();
    let mark = d.get_element_by_id(root, "mark").expect("mark element");
    let attrs = d.node(mark).attributes();
    assert_eq!(
        attrs.get("data-own").unwrap_or(""),
        "yes",
        "the new document's own observer must see its own mutation"
    );
    assert_eq!(
        attrs.get("data-fired").unwrap_or(""),
        "",
        "the replaced document's observer ran against the new document"
    );
}
