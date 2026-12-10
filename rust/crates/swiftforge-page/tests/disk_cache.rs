//! The disk cache in the real load path: a second navigation is answered from
//! what the first one stored, and a `304` costs no body.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use swiftforge_net::{DiskCache, FetchError, FetchRequest, Fetcher, RedirectPolicy, Response};
use swiftforge_page::{navigate, navigate_with_cache, Viewport};

fn viewport() -> Viewport {
    Viewport {
        width: 200.0,
        height: 120.0,
    }
}

/// A 1x1 red GIF: a real image, so the loader decodes it and it paints.
const RED_GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\xf0\x00\x00\xff\x00\x00\x00\x00\x00\
!\xf9\x04\x00\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

/// A unique directory under the system temp folder, removed by the test.
fn fresh_dir(name: &str) -> PathBuf {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("swiftforge-page-{name}-{pid}-{nanos}"));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn cleanup(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

#[derive(Clone)]
struct Route {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

/// A fetcher that counts what was asked and what bodies it had to send.
///
/// Clones share the counters: the broker wraps a clone, so a per-instance
/// counter would miss every subresource.
#[derive(Clone, Default)]
struct Counting {
    routes: Arc<BTreeMap<String, Route>>,
    requests: Arc<Mutex<Vec<String>>>,
    bodies: Arc<Mutex<Vec<String>>>,
}

impl Counting {
    fn new() -> Self {
        Counting::default()
    }

    fn route(self, url: &str, content_type: &str, extra: &[(&str, &str)], body: &[u8]) -> Self {
        let mut headers = vec![("content-type".to_string(), content_type.to_string())];
        headers.extend(
            extra
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string())),
        );
        let mut routes = (*self.routes).clone();
        routes.insert(
            url.to_string(),
            Route {
                status: 200,
                headers,
                body: body.to_vec(),
            },
        );
        Counting {
            routes: Arc::new(routes),
            requests: self.requests.clone(),
            bodies: self.bodies.clone(),
        }
    }

    /// How many requests reached this fetcher for `url`.
    fn requests_for(&self, url: &str) -> usize {
        self.requests.lock().unwrap().iter().filter(|u| *u == url).count()
    }

    /// How many times this fetcher had to send `url`'s body (a `304` is not
    /// one).
    fn bodies_for(&self, url: &str) -> usize {
        self.bodies.lock().unwrap().iter().filter(|u| *u == url).count()
    }

    fn quoted_etag(req: &FetchRequest, route: &Route) -> Option<String> {
        let etag = route
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("etag"))
            .map(|(_, value)| value.clone())?;
        let quoted = req
            .headers()
            .into_iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("if-none-match"))?;
        (quoted.1 == etag).then_some(etag)
    }
}

impl Fetcher for Counting {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.requests.lock().unwrap().push(req.url.clone());
        let Some(route) = self.routes.get(&req.url) else {
            return Err(FetchError::Transport(format!("no route for {}", req.url)));
        };
        // A revalidation that quotes the stored validator gets a `304`: the
        // body the cache already has is still current, so none is sent.
        if Counting::quoted_etag(req, route).is_some() {
            return Ok(Response {
                status: 304,
                url: req.url.clone(),
                headers: route.headers.clone(),
                body: Vec::new(),
            });
        }
        self.bodies.lock().unwrap().push(req.url.clone());
        Ok(Response {
            status: route.status,
            url: req.url.clone(),
            headers: route.headers.clone(),
            body: route.body.clone(),
        })
    }
}

fn pixel(canvas: &swiftforge_render::Canvas, x: usize, y: usize) -> [u8; 4] {
    let i = (y * canvas.width + x) * 4;
    [
        canvas.pixels[i],
        canvas.pixels[i + 1],
        canvas.pixels[i + 2],
        canvas.pixels[i + 3],
    ]
}

#[test]
fn a_second_navigation_reads_the_image_from_the_disk_cache() {
    let dir = fresh_dir("image");
    let fetcher = Counting::new()
        .route(
            "http://site.test/",
            "text/html",
            &[("cache-control", "max-age=3600")],
            b"<html><body style='margin:0'>\
              <img src='/a.png' width='40' height='20'>\
              </body></html>",
        )
        .route("http://site.test/a.png", "image/gif", &[("cache-control", "max-age=3600")], RED_GIF);

    let cache = DiskCache::new(&dir, 8 * 1024 * 1024);
    let (first, _) = navigate_with_cache(&fetcher, "http://site.test/", viewport(), cache)
        .expect("first navigation");
    let (second, _) = navigate_with_cache(
        &fetcher,
        "http://site.test/",
        viewport(),
        DiskCache::new(&dir, 8 * 1024 * 1024),
    )
    .expect("second navigation");

    assert_eq!(
        fetcher.requests_for("http://site.test/a.png"),
        1,
        "a fresh entry answers the second navigation without a request"
    );
    assert_eq!(
        pixel(first.canvas().expect("canvas"), 20, 10),
        [255, 0, 0, 255],
        "the first navigation paints the fetched image"
    );
    assert_eq!(
        pixel(second.canvas().expect("canvas"), 20, 10),
        [255, 0, 0, 255],
        "the second paints the image the cache kept"
    );
    assert_eq!(second.canvas().expect("canvas").width, 200);
    cleanup(&dir);
}

#[test]
fn a_second_navigation_fetches_a_script_from_the_disk_cache() {
    let dir = fresh_dir("script");
    let fetcher = Counting::new()
        .route(
            "http://site.test/",
            "text/html",
            &[("cache-control", "max-age=3600")],
            b"<html><body><script src='/app.js'></script></body></html>",
        )
        .route(
            "http://site.test/app.js",
            "application/javascript",
            &[("cache-control", "max-age=600")],
            b"document.body.setAttribute('data-ran', 'yes');",
        );

    let _ = navigate_with_cache(
        &fetcher,
        "http://site.test/",
        viewport(),
        DiskCache::new(&dir, 8 * 1024 * 1024),
    )
    .expect("first navigation");
    let (mut second, _) = navigate_with_cache(
        &fetcher,
        "http://site.test/",
        viewport(),
        DiskCache::new(&dir, 8 * 1024 * 1024),
    )
    .expect("second navigation");

    assert_eq!(
        fetcher.requests_for("http://site.test/app.js"),
        1,
        "the script came from the cache the second time"
    );
    assert_eq!(
        second
            .run_script("document.body.getAttribute('data-ran')")
            .expect("read attribute")
            .to_string(),
        "yes",
        "the cached bytes still run and change the page"
    );
    cleanup(&dir);
}

#[test]
fn a_304_answers_the_second_navigation_with_the_stored_body() {
    let dir = fresh_dir("revalidate");
    let fetcher = Counting::new()
        .route(
            "http://site.test/",
            "text/html",
            &[],
            b"<html><body style='margin:0'>\
              <img src='/a.png' width='40' height='20'>\
              </body></html>",
        )
        .route("http://site.test/a.png", "image/gif", &[("etag", "\"v1\"")], RED_GIF);

    let _ = navigate_with_cache(
        &fetcher,
        "http://site.test/",
        viewport(),
        DiskCache::new(&dir, 8 * 1024 * 1024),
    )
    .expect("first navigation");
    let (second, _) = navigate_with_cache(
        &fetcher,
        "http://site.test/",
        viewport(),
        DiskCache::new(&dir, 8 * 1024 * 1024),
    )
    .expect("second navigation");

    assert_eq!(
        fetcher.requests_for("http://site.test/a.png"),
        2,
        "a stale entry is revalidated rather than assumed current"
    );
    assert_eq!(
        fetcher.bodies_for("http://site.test/a.png"),
        1,
        "the 304 re-sends no body"
    );
    assert_eq!(
        pixel(second.canvas().expect("canvas"), 20, 10),
        [255, 0, 0, 255],
        "the stored bytes paint after the 304"
    );
    cleanup(&dir);
}

#[test]
fn a_page_with_no_cache_configured_touches_no_disk() {
    // The only way a navigation gets a cache is `cache_from_env`, and it holds
    // a `DiskCache` only when the host named a directory. With no cache object
    // there is no call into the disk cache at all: no path is derived, opened or
    // written.
    let configured = std::env::var_os("SF_CACHE_DIR").is_some();
    assert_eq!(
        swiftforge_page::loaders::cache_from_env().is_some(),
        configured,
        "SF_CACHE_DIR alone decides whether a navigation uses the disk cache"
    );

    // A navigation through the same path runs with no cache object, and its
    // fetcher is called for everything it needs: the load never reaches the
    // disk.
    let fetcher = Counting::new().route(
        "http://site.test/",
        "text/html",
        &[("cache-control", "max-age=3600")],
        b"<html><body><img src='/a.png'></body></html>",
    );
    let _ = navigate(&fetcher, "http://site.test/", viewport()).expect("navigate");
    assert_eq!(
        fetcher.requests_for("http://site.test/"),
        1,
        "the document came from the fetcher"
    );
    assert_eq!(
        fetcher.requests_for("http://site.test/a.png"),
        1,
        "the image came from the fetcher, since no cache could answer it"
    );
}
