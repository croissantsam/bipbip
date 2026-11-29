//! Networking tests using the offline MockFetcher (no real network).

use swiftforge_net::{Cache, CookieJar, Fetcher, MockFetcher, RedirectPolicy};

#[test]
fn fetch_simple() {
    let mut f = MockFetcher::new();
    f.route("http://example.com/", "text/html", "<p>hi</p>");
    let resp = f.fetch("http://example.com/", RedirectPolicy::default()).unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.content_type(), "text/html");
    assert_eq!(resp.into_resource().text(), "<p>hi</p>");
}

#[test]
fn follows_redirect() {
    let mut f = MockFetcher::new();
    f.redirect("http://example.com/a", "http://example.com/b");
    f.route("http://example.com/b", "text/html", "final");
    let resp = f.fetch("http://example.com/a", RedirectPolicy::default()).unwrap();
    assert_eq!(resp.url, "http://example.com/b");
    assert_eq!(resp.into_resource().text(), "final");
}

#[test]
fn relative_redirect_resolves() {
    let mut f = MockFetcher::new();
    f.redirect("http://example.com/dir/a", "/root");
    f.route("http://example.com/root", "text/html", "ok");
    let resp = f.fetch("http://example.com/dir/a", RedirectPolicy::default()).unwrap();
    assert_eq!(resp.url, "http://example.com/root");
}

#[test]
fn redirect_limit_enforced() {
    let mut f = MockFetcher::new();
    f.redirect("http://x/0", "http://x/1");
    f.redirect("http://x/1", "http://x/0");
    let err = f
        .fetch("http://x/0", RedirectPolicy { max: 3 })
        .unwrap_err();
    assert!(matches!(err, swiftforge_net::FetchError::TooManyRedirects));
}

#[test]
fn cookie_roundtrip() {
    let mut jar = CookieJar::new();
    jar.set_from_header("session=abc; path=/", "http://example.com/");
    let h = jar.header_for("http://example.com/page").unwrap();
    assert_eq!(h, "session=abc");
    assert!(jar.header_for("http://other.com/").is_none());
}

#[test]
fn cache_respects_max_age() {
    let mut f = MockFetcher::new();
    f.route("http://example.com/", "text/html", "body");
    let resp = f.fetch("http://example.com/", RedirectPolicy::default()).unwrap();
    let mut cache = Cache::new();
    cache.insert("http://example.com/".into(), resp.into_resource(), 100, Some("max-age=60"));
    assert!(cache.get("http://example.com/", 130).is_some());
    assert!(cache.get("http://example.com/", 200).is_none());
}

#[test]
fn missing_route_errors() {
    let f = MockFetcher::new();
    assert!(f.fetch("http://nope/", RedirectPolicy::default()).is_err());
}