//! Images load through the resource scheduler: four at once, and a navigation
//! that is cancelled issues no further request.
//!
//! The transport here is deliberately slow and shared across threads, so the
//! only way four requests can overlap is if the scheduler really runs them on
//! its workers. Nothing is asserted from a counter the page keeps itself.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use swiftforge_net::{FetchError, FetchRequest, Fetcher, LoadGroup, RedirectPolicy, Response};
use swiftforge_page::{navigate, navigate_with_options, NavigateOptions, Viewport};

fn viewport() -> Viewport {
    Viewport {
        width: 200.0,
        height: 120.0,
    }
}

/// A 1x1 red GIF: a real image, so the loader decodes it and it paints.
const RED_GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\xf0\x00\x00\xff\x00\x00\x00\x00\x00\
!\xf9\x04\x00\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

/// A fetcher that answers from a table, sleeps for every image, and counts how
/// many image requests are on the wire at the same time.
///
/// It also knows the navigation's [`LoadGroup`], so a test can cancel the
/// navigation from inside the transport — the moment a second navigation would
/// cancel the first one in a browser.
#[derive(Clone)]
struct Slow {
    routes: Arc<BTreeMap<String, Response>>,
    delay: Duration,
    in_flight: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    started: Arc<AtomicUsize>,
    /// Cancel the group when the `n`-th image request starts.
    cancel_on_image: Option<usize>,
    group: LoadGroup,
}

impl Slow {
    fn new(delay_ms: u64, cancel_on_image: Option<usize>, group: LoadGroup) -> Self {
        Slow {
            routes: Arc::new(BTreeMap::new()),
            delay: Duration::from_millis(delay_ms),
            in_flight: Arc::new(AtomicUsize::new(0)),
            peak: Arc::new(AtomicUsize::new(0)),
            started: Arc::new(AtomicUsize::new(0)),
            cancel_on_image,
            group,
        }
    }

    fn route(mut self, url: &str, content_type: &str, body: &[u8]) -> Self {
        let mut routes = (*self.routes).clone();
        routes.insert(
            url.to_string(),
            Response {
                status: 200,
                url: url.to_string(),
                headers: vec![("content-type".to_string(), content_type.to_string())],
                body: body.to_vec(),
            },
        );
        self.routes = Arc::new(routes);
        self
    }

    /// How many requests reached this transport at all.
    fn started(&self) -> usize {
        self.started.load(Ordering::SeqCst)
    }

    /// The most image requests that were in flight at one time.
    fn peak(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }
}

impl Fetcher for Slow {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        let Some(response) = self.routes.get(&req.url).cloned() else {
            return Err(FetchError::Transport(format!("no route for {}", req.url)));
        };
        let is_image = response
            .header("content-type")
            .map(|kind| kind.starts_with("image/"))
            .unwrap_or(false);
        if is_image {
            let started = self.started.fetch_add(1, Ordering::SeqCst) + 1;
            if let Some(limit) = self.cancel_on_image {
                if started >= limit {
                    self.group.cancel();
                }
            }
            let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(self.delay);
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(response)
    }
}

/// Four images, one per host, each answer held open for a while.
fn four_hosts(delay_ms: u64, cancel_on_image: Option<usize>, group: LoadGroup) -> Slow {
    let html = "<html><body style='margin:0'>\
        <img src='http://a.test/1.gif' width='20' height='20'>\
        <img src='http://b.test/2.gif' width='20' height='20'>\
        <img src='http://c.test/3.gif' width='20' height='20'>\
        <img src='http://d.test/4.gif' width='20' height='20'>\
        </body></html>";
    let fetcher = Slow::new(delay_ms, cancel_on_image, group).route(
        "http://site.test/",
        "text/html",
        html.as_bytes(),
    );
    ["a", "b", "c", "d"]
        .iter()
        .enumerate()
        .fold(fetcher, |fetcher, (index, host)| {
            fetcher.route(
                &format!("http://{host}.test/{}.gif", index + 1),
                "image/gif",
                RED_GIF,
            )
        })
}

/// Eight images on one host: more than the four workers, so a cancelled
/// navigation has requests left that it must not issue.
fn eight_images(delay_ms: u64, cancel_on_image: Option<usize>, group: LoadGroup) -> Slow {
    let mut html = String::from("<html><body style='margin:0'>");
    for index in 0..8 {
        html.push_str(&format!(
            "<img src='/img{index}.gif' width='10' height='10'>"
        ));
    }
    html.push_str("</body></html>");
    let fetcher = Slow::new(delay_ms, cancel_on_image, group).route(
        "http://site.test/",
        "text/html",
        html.as_bytes(),
    );
    (0..8).fold(fetcher, |fetcher, index| {
        fetcher.route(
            &format!("http://site.test/img{index}.gif"),
            "image/gif",
            RED_GIF,
        )
    })
}

#[test]
fn four_images_are_in_flight_at_once() {
    let group = LoadGroup::new();
    let fetcher = four_hosts(150, None, group.clone());
    let options = NavigateOptions {
        cache: None,
        group: group.clone(),
        stop: None,
    };

    let (page, report) = navigate_with_options(&fetcher, "http://site.test/", viewport(), options)
        .expect("navigation");

    assert_eq!(report.images, 4, "all four images loaded");
    assert!(report.failed.is_empty(), "no failures: {:?}", report.failed);
    assert_eq!(
        fetcher.peak(),
        4,
        "four images to four hosts were on the wire at the same time, not one after another"
    );
    assert_eq!(group.in_flight(), 0, "no request is left in flight");
    assert!(group.peak_in_flight() >= 4, "the group saw the same overlap");
    assert_eq!(page.canvas().expect("canvas").width, 200);
}

#[test]
fn a_navigation_cancels_the_pending_loads() {
    let group = LoadGroup::new();
    // The second image request cancels the navigation, as a newer navigation
    // would while this one is still loading its images.
    let fetcher = eight_images(150, Some(2), group.clone());
    let options = NavigateOptions {
        cache: None,
        group: group.clone(),
        stop: None,
    };

    let (_page, report) = navigate_with_options(&fetcher, "http://site.test/", viewport(), options)
        .expect("navigation");

    assert_eq!(
        report.cancelled, 8,
        "every image request of a cancelled navigation is reported cancelled"
    );
    assert_eq!(
        report.images, 0,
        "an answer that arrives after the cancellation is not used"
    );
    assert!(
        report.failed.is_empty(),
        "cancellation is not a failure: {:?}",
        report.failed
    );
    assert!(
        fetcher.started() <= 4,
        "the scheduler issued no request beyond the four workers already on the wire, saw {}",
        fetcher.started()
    );
}

/// A fetcher that holds stylesheet and script answers open, so a test can see
/// whether they overlap, and answers from a table with a per-URL delay.
#[derive(Clone)]
struct Parallel {
    routes: Arc<BTreeMap<String, Response>>,
    delays: Arc<BTreeMap<String, Duration>>,
    css_in_flight: Arc<AtomicUsize>,
    css_peak: Arc<AtomicUsize>,
    js_in_flight: Arc<AtomicUsize>,
    js_peak: Arc<AtomicUsize>,
}

impl Parallel {
    fn new() -> Self {
        Parallel {
            routes: Arc::default(),
            delays: Arc::default(),
            css_in_flight: Arc::default(),
            css_peak: Arc::default(),
            js_in_flight: Arc::default(),
            js_peak: Arc::default(),
        }
    }

    fn route(mut self, url: &str, content_type: &str, body: &str) -> Self {
        let mut routes = (*self.routes).clone();
        routes.insert(
            url.to_string(),
            Response {
                status: 200,
                url: url.to_string(),
                headers: vec![("content-type".to_string(), content_type.to_string())],
                body: body.as_bytes().to_vec(),
            },
        );
        self.routes = Arc::new(routes);
        self
    }

    fn delay(mut self, url: &str, ms: u64) -> Self {
        let mut delays = (*self.delays).clone();
        delays.insert(url.to_string(), Duration::from_millis(ms));
        self.delays = Arc::new(delays);
        self
    }

    fn css_peak(&self) -> usize {
        self.css_peak.load(Ordering::SeqCst)
    }

    fn js_peak(&self) -> usize {
        self.js_peak.load(Ordering::SeqCst)
    }
}

impl Fetcher for Parallel {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        let Some(response) = self.routes.get(&req.url).cloned() else {
            return Err(FetchError::Transport(format!("no route for {}", req.url)));
        };
        let content_type = response.header("content-type").unwrap_or("").to_string();
        let counter = if content_type.starts_with("text/css") {
            Some((&self.css_in_flight, &self.css_peak))
        } else if content_type.contains("javascript") {
            Some((&self.js_in_flight, &self.js_peak))
        } else {
            None
        };
        if let Some((in_flight, peak)) = counter {
            let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            let wait = self.delays.get(&req.url).copied().unwrap_or_default();
            std::thread::sleep(wait);
            in_flight.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(response)
    }
}

fn pixel(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
    let i = (y * width + x) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

#[test]
fn stylesheets_fetch_at_the_same_time_and_cascade_in_document_order() {
    // The last stylesheet answers first and the first answers last: only a
    // cascade applied in document order can end on the last sheet's colour.
    let html = "<html><head>\
        <link rel='stylesheet' href='http://a.test/1.css'>\
        <link rel='stylesheet' href='http://b.test/2.css'>\
        <link rel='stylesheet' href='http://c.test/3.css'>\
        <link rel='stylesheet' href='http://d.test/4.css'>\
        </head><body style='margin:0'></body></html>";
    let fetcher = Parallel::new()
        .route("http://site.test/", "text/html", html)
        .route("http://a.test/1.css", "text/css", "body { background-color: #ff0000 }")
        .route("http://b.test/2.css", "text/css", "body { background-color: #00ff00 }")
        .route("http://c.test/3.css", "text/css", "body { background-color: #0000ff }")
        .route("http://d.test/4.css", "text/css", "body { background-color: #00ffff }")
        // Every answer is held open long enough for the four workers to be on
        // the wire together; the last sheet still answers first.
        .delay("http://a.test/1.css", 350)
        .delay("http://b.test/2.css", 300)
        .delay("http://c.test/3.css", 250)
        .delay("http://d.test/4.css", 100);

    let (page, report) = navigate(&fetcher, "http://site.test/", viewport()).expect("navigation");

    assert_eq!(report.stylesheets, 4, "all four stylesheets loaded");
    assert!(report.failed.is_empty(), "no failures: {:?}", report.failed);
    assert_eq!(
        fetcher.css_peak(),
        4,
        "four stylesheets to four hosts were on the wire at the same time"
    );
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        pixel(&canvas.pixels, canvas.width, 100, 100),
        [0, 255, 255, 255],
        "the last stylesheet in the document wins, not the last one to arrive"
    );
}

#[test]
fn a_later_classic_script_waits_for_an_earlier_one_that_arrived_last() {
    let html = "<html><body style='margin:0'>\
        <script src='http://a.test/first.js'></script>\
        <script src='http://b.test/second.js'></script>\
        </body></html>";
    let fetcher = Parallel::new()
        .route("http://site.test/", "text/html", html)
        .route("http://a.test/first.js", "text/javascript", "window.order = ['first'];")
        .route(
            "http://b.test/second.js",
            "text/javascript",
            "window.order.push('second'); window.orderText = window.order.join(',');",
        )
        .delay("http://a.test/first.js", 200)
        // Both answers are held open, so the two requests really are on the
        // wire together; the first still lands last and still runs first.
        .delay("http://b.test/second.js", 150);

    let (mut page, report) = navigate(&fetcher, "http://site.test/", viewport()).expect("navigation");

    assert_eq!(report.scripts, 2, "both scripts ran");
    assert!(report.failed.is_empty(), "no failures: {:?}", report.failed);
    assert_eq!(
        fetcher.js_peak(),
        2,
        "the two scripts were on the wire at the same time"
    );
    assert_eq!(
        page.eval_for_test("window.orderText"),
        "first,second",
        "the second script saw the first one's side effect"
    );
}

#[test]
fn a_group_cancelled_before_the_images_load_issues_no_request() {
    let group = LoadGroup::new();
    group.cancel();
    let fetcher = eight_images(0, None, group.clone());
    let options = NavigateOptions {
        cache: None,
        group: group.clone(),
        stop: None,
    };

    let (page, report) = navigate_with_options(&fetcher, "http://site.test/", viewport(), options)
        .expect("a cancelled document still lands");

    assert!(report.final_url.ends_with("site.test/"));
    assert_eq!(fetcher.started(), 0, "no cancelled request reached the transport");
    assert_eq!(report.cancelled, 8, "each image is reported cancelled");
    assert_eq!(report.images, 0);
    assert!(report.failed.is_empty());
    assert_eq!(page.canvas().expect("canvas").width, 200);
}
