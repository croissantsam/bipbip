//! A stale entry is revalidated with the validator the server gave it, and a
//! `304` reuses the stored body instead of sending it again.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use swiftforge_net::disk_cache::DiskCache;
use swiftforge_net::{
    FetchError, FetchRequest, Fetcher, RedirectPolicy, RevalidatingFetcher, Response,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "sf-net-revalidate-{tag}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("temp root");
    root
}

/// An origin that serves one body with an ETag, then answers `304` when asked
/// whether that ETag is still current.
struct Origin {
    seen: Arc<RefCell<Vec<FetchRequest>>>,
    body: &'static str,
}

impl Fetcher for Origin {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.seen.borrow_mut().push(req.clone());
        let conditional = req.extra_headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("if-none-match") && value == "\"v1\""
        });
        Ok(Response {
            status: if conditional { 304 } else { 200 },
            url: req.url.clone(),
            headers: vec![
                ("content-type".into(), "text/html; charset=utf-8".into()),
                ("etag".into(), "\"v1\"".into()),
            ],
            body: if conditional {
                Vec::new()
            } else {
                self.body.as_bytes().to_vec()
            },
        })
    }
}

#[test]
fn a_304_answers_with_the_stored_body() {
    let root = temp_root("304");
    let cache = DiskCache::new(&root, 1 << 20);
    let seen = Arc::new(RefCell::new(Vec::new()));
    let fetcher = RevalidatingFetcher::new(
        Origin {
            seen: Arc::clone(&seen),
            body: "stored body",
        },
        cache,
    );
    fetcher.set_now(10);

    let first = fetcher
        .fetch("https://a.example/page", RedirectPolicy::default())
        .expect("first fetch");
    assert_eq!(first.body, b"stored body");

    let second = fetcher
        .fetch("https://a.example/page", RedirectPolicy::default())
        .expect("revalidation");
    assert_eq!(second.status, 200, "a 304 is turned into the stored answer");
    assert_eq!(second.body, b"stored body", "the body comes from the cache");
    assert_eq!(second.text(), "stored body");

    let requests = seen.borrow();
    assert_eq!(requests.len(), 2, "two requests were sent");
    assert!(
        requests[1].extra_headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("if-none-match") && value == "\"v1\""
        }),
        "the revalidation quotes the previous ETag: {:?}",
        requests[1].extra_headers
    );
    drop(requests);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_response_that_forbids_storage_is_not_written() {
    let root = temp_root("no-store");
    let cache = DiskCache::new(&root, 1 << 20);
    let fetcher = RevalidatingFetcher::new(
        OneShot {
            response: Response {
                status: 200,
                url: String::new(),
                headers: vec![("cache-control".into(), "no-store".into())],
                body: b"secret".to_vec(),
            },
        },
        cache,
    );
    fetcher
        .fetch("https://a.example/private", RedirectPolicy::default())
        .expect("fetch");
    assert!(
        fetcher.cache().get("https://a.example/private").is_none(),
        "no-store must keep the body off the disk"
    );
    let _ = std::fs::remove_dir_all(&root);
}

struct OneShot {
    response: Response,
}

impl Fetcher for OneShot {
    fn fetch(&self, url: &str, _policy: RedirectPolicy) -> Result<Response, FetchError> {
        let mut response = self.response.clone();
        response.url = url.to_string();
        Ok(response)
    }
}
