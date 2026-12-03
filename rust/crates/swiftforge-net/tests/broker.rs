//! The broker is the only place identity headers and cookies are decided.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_net::{
    Credentials, FetchError, FetchRequest, Fetcher, FetcherBroker, RedirectPolicy, ReferrerPolicy,
    ResourceKind, ResourceRequest, Response,
};

#[derive(Clone, Default)]
struct RecordingFetcher {
    seen: Rc<RefCell<Vec<FetchRequest>>>,
    set_cookie: Rc<RefCell<Vec<String>>>,
}

impl RecordingFetcher {
    fn with_cookies(values: &[&str]) -> Self {
        RecordingFetcher {
            seen: Rc::default(),
            set_cookie: Rc::new(RefCell::new(values.iter().map(|s| s.to_string()).collect())),
        }
    }

    fn requests(&self) -> Vec<FetchRequest> {
        self.seen.borrow().clone()
    }
}

impl Fetcher for RecordingFetcher {
    fn fetch(&self, _url: &str, _policy: RedirectPolicy) -> Result<Response, FetchError> {
        Err(FetchError::Transport("tests go through fetch_request".into()))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.seen.borrow_mut().push(req.clone());
        let mut headers = vec![("content-type".to_string(), "text/html".to_string())];
        for value in self.set_cookie.borrow().iter() {
            headers.push(("Set-Cookie".to_string(), value.clone()));
        }
        Ok(Response {
            status: 200,
            url: req.url.clone(),
            headers,
            body: b"ok".to_vec(),
        })
    }
}

#[test]
fn the_policy_the_documents_process_reports_is_applied() {
    let fetcher = RecordingFetcher::default();
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);
    broker.set_document("https://a.example/page");

    // Without a reported policy the engine default applies: same-origin, so the
    // full document URL travels.
    broker
        .fetch_resource(&ResourceRequest::get("https://a.example/x", ResourceKind::Image))
        .unwrap();
    assert_eq!(
        header(&rec.requests()[0], "referer").as_deref(),
        Some("https://a.example/page")
    );

    // A policy the document's own process read from `<meta>` and reported.
    broker
        .fetch_resource_with_policy(
            &ResourceRequest::get("https://a.example/y", ResourceKind::Image),
            Some(ReferrerPolicy::NoReferrer),
        )
        .unwrap();
    assert_eq!(header(&rec.requests()[1], "referer"), None);

    // The broker still composes the value: `origin` sends the origin only, even
    // same-origin, so the renderer cannot forge a referrer of its own.
    broker
        .fetch_resource_with_policy(
            &ResourceRequest::get("https://a.example/z", ResourceKind::Image),
            Some(ReferrerPolicy::Origin),
        )
        .unwrap();
    assert_eq!(
        header(&rec.requests()[2], "referer").as_deref(),
        Some("https://a.example")
    );
}

fn header(req: &FetchRequest, name: &str) -> Option<String> {
    req.headers()
        .into_iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v)
}

#[test]
fn subresource_carries_document_origin_and_referrer() {
    let fetcher = RecordingFetcher::default();
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);
    broker.set_document("https://a.example/page");

    broker
        .fetch("https://a.example/app.js", RedirectPolicy::default())
        .expect("fetch");

    let req = &rec.requests()[0];
    assert_eq!(header(req, "origin").as_deref(), Some("https://a.example"));
    assert_eq!(
        header(req, "referer").as_deref(),
        Some("https://a.example/page")
    );
}

#[test]
fn cross_origin_referrer_is_trimmed_to_the_origin() {
    let fetcher = RecordingFetcher::default();
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);
    broker.set_document("https://a.example/deep/page");

    broker
        .fetch("https://cdn.example/lib.js", RedirectPolicy::default())
        .expect("fetch");

    let req = &rec.requests()[0];
    assert_eq!(header(req, "origin").as_deref(), Some("https://a.example"));
    assert_eq!(
        header(req, "referer").as_deref(),
        Some("https://a.example")
    );
}

#[test]
fn the_documents_referrer_policy_is_honoured() {
    let fetcher = RecordingFetcher::default();
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);
    let policy = |value: &str| vec![("referrer-policy".to_string(), value.to_string())];

    // `no-referrer`: nothing at all travels, same-origin included.
    broker.set_document_with_headers("https://a.example/deep/page", &policy("no-referrer"));
    broker
        .fetch("https://a.example/app.js", RedirectPolicy::default())
        .expect("same-origin");
    assert_eq!(header(&rec.requests()[0], "referer"), None);

    // `origin`: the origin only, even for a same-origin request.
    broker.set_document_with_headers("https://a.example/deep/page", &policy("origin"));
    broker
        .fetch("https://a.example/app.js", RedirectPolicy::default())
        .expect("same-origin");
    assert_eq!(
        header(&rec.requests()[1], "referer").as_deref(),
        Some("https://a.example")
    );

    // `unsafe-url`: the whole URL, on a cross-origin request too.
    broker.set_document_with_headers("https://a.example/deep/page", &policy("unsafe-url"));
    broker
        .fetch("https://cdn.example/lib.js", RedirectPolicy::default())
        .expect("cross-origin");
    assert_eq!(
        header(&rec.requests()[2], "referer").as_deref(),
        Some("https://a.example/deep/page")
    );

    // A new document without the header goes back to the engine default.
    broker.set_document("https://a.example/deep/page");
    broker
        .fetch("https://cdn.example/lib.js", RedirectPolicy::default())
        .expect("cross-origin");
    assert_eq!(
        header(&rec.requests()[3], "referer").as_deref(),
        Some("https://a.example"),
        "a policy must not leak into the next document"
    );
}

#[test]
fn a_downgrading_request_sends_no_referrer_by_default() {
    let fetcher = RecordingFetcher::default();
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);
    broker.set_document("https://a.example/page");

    broker
        .fetch("http://a.example/insecure", RedirectPolicy::default())
        .expect("http");

    assert_eq!(
        header(&rec.requests()[0], "referer"),
        None,
        "an https document must not leak its URL to an http request"
    );
    assert_eq!(
        header(&rec.requests()[0], "origin"),
        Some("https://a.example".to_string()),
        "the origin header is not a referrer and is unaffected"
    );
}

#[test]
fn top_level_request_has_no_identity_headers() {
    let fetcher = RecordingFetcher::default();
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);

    broker
        .fetch("https://a.example/", RedirectPolicy::default())
        .expect("fetch");

    let req = &rec.requests()[0];
    assert_eq!(header(req, "origin"), None);
    assert_eq!(header(req, "referer"), None);
    assert_eq!(header(req, "cookie"), None);
}

#[test]
fn set_cookie_is_stored_and_sent_back() {
    let fetcher = RecordingFetcher::with_cookies(&["sid=abc; Path=/"]);
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);
    broker.set_document("https://a.example/login");

    broker
        .fetch("https://a.example/login", RedirectPolicy::default())
        .expect("login");
    assert_eq!(broker.with_jar(|j| j.len()), 1);

    broker
        .fetch("https://a.example/api", RedirectPolicy::default())
        .expect("api");

    let req = &rec.requests()[1];
    assert_eq!(header(req, "cookie").as_deref(), Some("sid=abc"));
}

#[test]
fn credentials_omit_neither_sends_nor_stores_cookies() {
    let fetcher = RecordingFetcher::with_cookies(&["sid=abc; Path=/"]);
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);
    broker.set_document("https://a.example/");

    broker
        .fetch_resource(
            &ResourceRequest::get("https://a.example/beacon", ResourceKind::Other)
                .with_credentials(Credentials::Omit),
        )
        .expect("beacon");

    let req = &rec.requests()[0];
    assert_eq!(header(req, "cookie"), None);
    assert_eq!(broker.with_jar(|j| j.len()), 0);
}

#[test]
fn credentials_same_origin_withholds_cross_origin_cookies() {
    let fetcher = RecordingFetcher::with_cookies(&["sid=abc; Path=/"]);
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);
    broker.set_document("https://a.example/");

    // Seed a cookie for a.example.
    broker
        .fetch("https://a.example/seed", RedirectPolicy::default())
        .expect("seed");

    broker
        .fetch_resource(
            &ResourceRequest::get("https://other.example/x", ResourceKind::Other)
                .with_credentials(Credentials::SameOrigin),
        )
        .expect("cross-origin");

    let req = &rec.requests()[1];
    assert_eq!(req.url, "https://other.example/x");
    assert_eq!(header(req, "cookie"), None);
}

#[test]
fn secure_cookies_are_not_sent_over_http() {
    let fetcher = RecordingFetcher::with_cookies(&["sid=abc; Secure; Path=/"]);
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);
    broker.set_document("https://a.example/");

    broker
        .fetch("https://a.example/seed", RedirectPolicy::default())
        .expect("seed");
    broker
        .fetch("http://a.example/downgrade", RedirectPolicy::default())
        .expect("http");

    let req = &rec.requests()[1];
    assert_eq!(header(req, "cookie"), None);
}

#[test]
fn partitioned_cookies_are_scoped_to_the_top_level_site() {
    let fetcher = RecordingFetcher::with_cookies(&["pid=1; Secure; Partitioned; Path=/"]);
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);

    broker.set_document("https://a.example/");
    broker
        .fetch("https://a.example/seed", RedirectPolicy::default())
        .expect("seed");
    broker
        .fetch("https://a.example/again", RedirectPolicy::default())
        .expect("same site");
    assert_eq!(
        header(&rec.requests()[1], "cookie").as_deref(),
        Some("pid=1")
    );

    // Same request URL, different top-level site: the partitioned cookie is not
    // visible (third-party isolation).
    broker.set_document("https://b.example/");
    broker
        .fetch("https://a.example/third-party", RedirectPolicy::default())
        .expect("third party");
    assert_eq!(header(&rec.requests()[2], "cookie"), None);
}

#[test]
fn unsupported_schemes_are_refused_before_any_fetch() {
    let fetcher = RecordingFetcher::default();
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);
    broker.set_document("https://a.example/");

    let err = broker
        .fetch("ftp://a.example/file", RedirectPolicy::default())
        .unwrap_err();
    assert!(matches!(err, FetchError::UnsupportedScheme(s) if s == "ftp"));
    assert!(rec.requests().is_empty());
}

#[test]
fn file_requests_pass_through_without_identity() {
    let fetcher = RecordingFetcher::default();
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);
    broker.set_document("file:///tmp/index.html");

    broker
        .fetch("file:///tmp/style.css", RedirectPolicy::default())
        .expect("file");

    let req = &rec.requests()[0];
    assert_eq!(header(req, "cookie"), None);
    assert_eq!(header(req, "referer"), None);
}

#[test]
fn a_post_request_reaches_the_fetcher_with_its_body() {
    let fetcher = RecordingFetcher::default();
    let rec = fetcher.clone();
    let broker = FetcherBroker::new(fetcher);
    broker.set_document("https://a.example/form.html");

    broker
        .fetch_resource(&ResourceRequest::post(
            "https://a.example/login",
            ResourceKind::Document,
            "user=me+and+you",
        ))
        .expect("post");

    let req = &rec.requests()[0];
    assert_eq!(req.method, swiftforge_net::Method::Post);
    assert_eq!(
        req.body.as_deref(),
        Some("user=me+and+you".as_bytes()),
        "the broker must forward the form's encoding, not drop it"
    );
    assert_eq!(
        header(req, "content-type").as_deref(),
        Some("application/x-www-form-urlencoded")
    );
    // Identity headers are still the engine's, on a submission too.
    assert_eq!(header(req, "origin").as_deref(), Some("https://a.example"));
}
