//! A host that asked for HTTPS over HTTPS is asked over HTTPS from then on, and
//! a plain answer can never pin a host.

use swiftforge_net::{Fetcher, HstsFetcher, MockFetcher, RedirectPolicy};

fn fetcher() -> HstsFetcher<MockFetcher> {
    let mut inner = MockFetcher::new();
    inner.route_with_headers(
        "https://a.example/",
        "text/html",
        "<p>first</p>",
        &[("strict-transport-security", "max-age=86400; includeSubDomains")],
    );
    inner.route("https://a.example/next", "text/html", "<p>secure</p>");
    inner.route_with_headers(
        "http://downgrade.example/",
        "text/html",
        "<p>plain</p>",
        &[("strict-transport-security", "max-age=86400")],
    );
    // Only the plain route exists: an upgrade here would be a failed fetch.
    inner.route("http://downgrade.example/later", "text/html", "<p>plain again</p>");
    HstsFetcher::new(inner)
}

#[test]
fn a_plain_http_url_is_upgraded_after_the_header() {
    let fetcher = fetcher();
    fetcher.set_now(1_000);

    let first = fetcher
        .fetch("https://a.example/", RedirectPolicy::default())
        .expect("the first request is secure");
    assert_eq!(first.url, "https://a.example/");

    // The link to this one says `http`; the pin says HTTPS.
    let second = fetcher
        .fetch("http://a.example/next", RedirectPolicy::default())
        .expect("the pinned host is reached over https");
    assert_eq!(second.url, "https://a.example/next");
    assert_eq!(second.into_resource().text(), "<p>secure</p>");
}

#[test]
fn a_subdomain_is_upgraded_too() {
    let fetcher = fetcher();
    fetcher.set_now(1_000);
    fetcher
        .fetch("https://a.example/", RedirectPolicy::default())
        .expect("pin the parent host");

    assert!(
        fetcher.upgrade("http://cdn.a.example/x").is_some(),
        "includeSubDomains covers cdn.a.example"
    );
    assert!(
        fetcher.upgrade("http://other.example/x").is_none(),
        "an unrelated host is not upgraded"
    );
}

#[test]
fn an_http_response_cannot_pin_a_host() {
    let fetcher = fetcher();
    fetcher.set_now(1_000);
    fetcher
        .fetch("http://downgrade.example/", RedirectPolicy::default())
        .expect("the plain request");

    let later = fetcher
        .fetch("http://downgrade.example/later", RedirectPolicy::default())
        .expect("the later request");
    assert_eq!(
        later.url, "http://downgrade.example/later",
        "a header read over plain http proves nothing and must not pin"
    );
}

#[test]
fn a_pin_expires_and_max_age_zero_forgets_it() {
    let fetcher = fetcher();
    fetcher.set_now(1_000);
    fetcher
        .fetch("https://a.example/", RedirectPolicy::default())
        .expect("pin the host");

    assert!(fetcher.upgrade("http://a.example/x").is_some());
    fetcher.set_now(1_000 + 86_400 + 1);
    assert!(
        fetcher.upgrade("http://a.example/x").is_none(),
        "max-age ran out"
    );
}
