//! `navigate` must route every load through the broker: identity headers come
//! from the engine and cookies learned from a stylesheet reach later requests.

use std::sync::{Arc, Mutex};

use swiftforge_net::{FetchError, FetchRequest, Fetcher, RedirectPolicy, Response};
use swiftforge_page::{navigate, Viewport};

#[derive(Clone, Default)]
struct RecordingFetcher {
    seen: Arc<Mutex<Vec<FetchRequest>>>,
    /// `Referrer-Policy` the document response carries, when a test sets one.
    referrer_policy: Arc<Mutex<Option<String>>>,
    /// The document body, when a test needs a different `<head>`.
    html: Arc<Mutex<Option<String>>>,
}

impl RecordingFetcher {
    fn respond(&self, url: &str) -> Result<Response, FetchError> {
        let default_html = "<html><head><link rel='stylesheet' href='/style.css'></head>\
                  <body><img src='/logo.png'></body></html>"
            .to_string();
        let document = self.html.lock().unwrap().clone().unwrap_or(default_html);
        let (content_type, body, cookies): (&str, Vec<u8>, &[&str]) = match url {
            "https://site.test/" => ("text/html", document.into_bytes(), &[]),
            "https://site.test/style.css" => ("text/css", b"body { color: #123456; }".to_vec(), &[
                "theme=dark; Path=/",
            ]),
            "https://site.test/logo.png" => ("image/png", vec![0x89, b'P', b'N', b'G'], &[]),
            other => return Err(FetchError::Transport(format!("no route for {other}"))),
        };
        let mut headers = vec![("content-type".to_string(), content_type.to_string())];
        for cookie in cookies {
            headers.push(("set-cookie".to_string(), cookie.to_string()));
        }
        if url == "https://site.test/" {
            if let Some(policy) = self.referrer_policy.lock().unwrap().clone() {
                headers.push(("referrer-policy".to_string(), policy));
            }
        }
        Ok(Response {
            status: 200,
            url: url.to_string(),
            headers,
            body,
        })
    }
}

impl Fetcher for RecordingFetcher {
    fn fetch(&self, url: &str, _policy: RedirectPolicy) -> Result<Response, FetchError> {
        // The document navigation reaches the fetcher this way: the browser is
        // the initiator, so there is no identity to attach.
        self.seen.lock().unwrap().push(FetchRequest::get(url));
        self.respond(url)
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.seen.lock().unwrap().push(req.clone());
        self.respond(&req.url)
    }
}

fn vp() -> Viewport {
    Viewport {
        width: 800.0,
        height: 600.0,
    }
}

fn header(req: &FetchRequest, name: &str) -> Option<String> {
    req.headers()
        .into_iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v)
}

#[test]
fn the_documents_referrer_policy_reaches_its_subresources() {
    let fetcher = RecordingFetcher::default();
    *fetcher.referrer_policy.lock().unwrap() = Some("no-referrer".to_string());
    let seen = fetcher.seen.clone();

    let (_page, report) = navigate(&fetcher, "https://site.test/", vp()).expect("navigate");
    assert!(report.failed.is_empty(), "failed: {:?}", report.failed);

    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 3, "document, stylesheet, image");
    for request in requests.iter().skip(1) {
        assert_eq!(
            header(request, "referer"),
            None,
            "{} carried a referrer against the document's policy",
            request.url
        );
    }
}

/// A document whose `<meta name="referrer">` says `no-referrer`, with the two
/// subresources the fixture loads.
fn document_with_meta_referrer(content: &str) -> String {
    format!(
        "<html><head><meta name='referrer' content='{content}'>\
         <link rel='stylesheet' href='/style.css'></head>\
         <body><img src='/logo.png'></body></html>"
    )
}

/// The `Referer` every subresource of a navigation carried.
fn subresource_referers(fetcher: &RecordingFetcher) -> Vec<Option<String>> {
    fetcher
        .seen
        .lock()
        .unwrap()
        .iter()
        .skip(1)
        .map(|request| header(request, "referer"))
        .collect()
}

#[test]
fn a_meta_referrer_policy_applies_when_no_header_did() {
    let fetcher = RecordingFetcher::default();
    *fetcher.html.lock().unwrap() = Some(document_with_meta_referrer("no-referrer"));

    let (_page, report) = navigate(&fetcher, "https://site.test/", vp()).expect("navigate");
    assert!(report.failed.is_empty(), "failed: {:?}", report.failed);
    assert_eq!(
        subresource_referers(&fetcher),
        vec![None, None],
        "the document's <meta> policy was ignored"
    );
}

#[test]
fn a_response_header_beats_the_meta_referrer() {
    let fetcher = RecordingFetcher::default();
    // The document says `no-referrer`; the header says `unsafe-url`.
    *fetcher.html.lock().unwrap() = Some(document_with_meta_referrer("no-referrer"));
    *fetcher.referrer_policy.lock().unwrap() = Some("unsafe-url".to_string());

    let (_page, report) = navigate(&fetcher, "https://site.test/", vp()).expect("navigate");
    assert!(report.failed.is_empty(), "failed: {:?}", report.failed);
    // Same-origin under `unsafe-url`: the full URL, as the header asked.
    assert_eq!(
        subresource_referers(&fetcher),
        vec![Some("https://site.test/".into()), Some("https://site.test/".into())]
    );
}

#[test]
fn an_unknown_meta_referrer_leaves_the_engine_default() {
    let fetcher = RecordingFetcher::default();
    *fetcher.html.lock().unwrap() = Some(document_with_meta_referrer("whatever"));

    let (_page, report) = navigate(&fetcher, "https://site.test/", vp()).expect("navigate");
    assert!(report.failed.is_empty(), "failed: {:?}", report.failed);
    // The engine default (`strict-origin-when-cross-origin`) still applies: a
    // same-origin subresource carries the full URL.
    assert_eq!(
        subresource_referers(&fetcher),
        vec![Some("https://site.test/".into()), Some("https://site.test/".into())]
    );
}

#[test]
#[test]
fn every_navigation_load_goes_through_the_broker() {
    let fetcher = RecordingFetcher::default();
    let seen = fetcher.seen.clone();

    let (_page, report) = navigate(&fetcher, "https://site.test/", vp()).expect("navigate");
    assert!(report.failed.is_empty(), "failed: {:?}", report.failed);
    assert_eq!(report.stylesheets, 1);
    assert_eq!(report.images, 1);

    let requests = seen.lock().unwrap();
    let urls: Vec<&str> = requests.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        vec![
            "https://site.test/",
            "https://site.test/style.css",
            "https://site.test/logo.png"
        ]
    );

    // The document request carries no identity: it is the navigation itself.
    assert_eq!(header(&requests[0], "origin"), None);
    assert_eq!(header(&requests[0], "referer"), None);

    // The stylesheet request is the engine speaking for the document.
    assert_eq!(
        header(&requests[1], "origin").as_deref(),
        Some("https://site.test")
    );
    assert_eq!(
        header(&requests[1], "referer").as_deref(),
        Some("https://site.test/")
    );

    // The cookie set by the stylesheet response is sent on the next load.
    assert_eq!(
        header(&requests[2], "cookie").as_deref(),
        Some("theme=dark")
    );
}
