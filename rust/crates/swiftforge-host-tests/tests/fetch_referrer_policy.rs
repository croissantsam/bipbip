//! A document's `Referrer-Policy` decides what `fetch` says about where the
//! request came from. Page script cannot choose it: the policy is the engine's,
//! and `referer` is one of the headers a page may not set.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_net::{FetchError, FetchRequest, Fetcher, RedirectPolicy, Response};
use swiftforge_origin::ReferrerPolicy;
use swiftforge_webapi::{EventLoop, WebContext};

#[derive(Default)]
struct RecordingFetcher {
    requests: RefCell<Vec<Vec<(String, String)>>>,
}

impl Fetcher for RecordingFetcher {
    fn fetch(&self, _url: &str, _policy: RedirectPolicy) -> Result<Response, FetchError> {
        Err(FetchError::Transport("tests use fetch_request".into()))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.requests.borrow_mut().push(req.headers());
        Ok(Response {
            status: 200,
            url: req.url.clone(),
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: b"{\"ok\":true}".to_vec(),
        })
    }
}

fn setup() -> (WebContext, Interpreter<'static>) {
    let parsed = parse("<div id='a'></div>");
    let dom = Rc::new(RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

fn header(headers: &[(String, String)], name: &str) -> Option<String> {
    headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
}

fn fetched_headers(policy: Option<ReferrerPolicy>, url: &str) -> Vec<(String, String)> {
    let (ctx, mut interp) = setup();
    let rec = Rc::new(RecordingFetcher::default());
    ctx.set_fetcher(rec.clone());
    ctx.set_page_url("https://a.example/deep/page".into());
    if let Some(policy) = policy {
        ctx.set_referrer_policy(policy);
    }
    run(&ctx, &mut interp, &format!("fetch('{url}');"));
    let requests = rec.requests.borrow();
    assert_eq!(requests.len(), 1, "one request recorded");
    requests[0].clone()
}

#[test]
fn no_referrer_sends_nothing_at_all() {
    let headers = fetched_headers(Some(ReferrerPolicy::NoReferrer), "https://a.example/api");
    assert_eq!(
        header(&headers, "referer"),
        None,
        "a no-referrer document must not leak its URL, same-origin included"
    );
    assert_eq!(
        header(&headers, "origin").as_deref(),
        Some("https://a.example"),
        "the origin header is not a referrer"
    );
}

#[test]
fn origin_sends_only_the_origin_same_origin() {
    let headers = fetched_headers(Some(ReferrerPolicy::Origin), "https://a.example/api");
    assert_eq!(
        header(&headers, "referer").as_deref(),
        Some("https://a.example")
    );
}

#[test]
fn same_origin_policy_withholds_the_referrer_cross_origin() {
    let headers = fetched_headers(Some(ReferrerPolicy::SameOrigin), "https://b.example/api");
    assert_eq!(header(&headers, "referer"), None);
}

#[test]
fn unsafe_url_sends_the_full_url_cross_origin() {
    let headers = fetched_headers(Some(ReferrerPolicy::UnsafeUrl), "https://b.example/api");
    assert_eq!(
        header(&headers, "referer").as_deref(),
        Some("https://a.example/deep/page")
    );
}

#[test]
fn a_page_cannot_override_the_referrer_with_a_header() {
    let (ctx, mut interp) = setup();
    let rec = Rc::new(RecordingFetcher::default());
    ctx.set_fetcher(rec.clone());
    ctx.set_page_url("https://a.example/deep/page".into());
    ctx.set_referrer_policy(ReferrerPolicy::NoReferrer);

    run(
        &ctx,
        &mut interp,
        "fetch('https://a.example/api', { headers: { referer: 'https://evil.example/' } });",
    );

    let requests = rec.requests.borrow();
    assert_eq!(
        header(&requests[0], "referer"),
        None,
        "the engine owns `referer`; a page-set one is dropped, not honoured"
    );
}
