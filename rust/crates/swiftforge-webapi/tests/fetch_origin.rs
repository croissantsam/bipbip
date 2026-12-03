//! `fetch` identity headers come from the engine, not from page script.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_net::{FetchError, FetchRequest, Fetcher, RedirectPolicy, Response};
use swiftforge_webapi::{EventLoop, WebContext};

#[derive(Default)]
struct RecordingFetcher {
    requests: RefCell<Vec<Vec<(String, String)>>>,
    /// Extra headers every response carries (e.g. `access-control-allow-origin`).
    response_headers: RefCell<Vec<(String, String)>>,
}

impl RecordingFetcher {
    fn with_cors(value: &str) -> Self {
        let fetcher = RecordingFetcher::default();
        fetcher.response_headers.borrow_mut().push((
            "access-control-allow-origin".to_string(),
            value.to_string(),
        ));
        fetcher
    }
}

impl Fetcher for RecordingFetcher {
    fn fetch(&self, _url: &str, _policy: RedirectPolicy) -> Result<Response, FetchError> {
        Err(FetchError::Transport("tests use fetch_request".into()))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.requests.borrow_mut().push(req.headers());
        let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
        headers.extend(self.response_headers.borrow().iter().cloned());
        Ok(Response {
            status: 200,
            url: req.url.clone(),
            headers,
            body: b"{\"ok\":true}".to_vec(),
        })
    }
}

fn setup() -> (WebContext, Interpreter<'static>) {
    let parsed = parse("<div id='a'></div>");
    let dom = std::rc::Rc::new(std::cell::RefCell::new(parsed));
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

#[test]
fn fetch_carries_origin_and_same_origin_referrer() {
    let (ctx, mut interp) = setup();
    let rec = Rc::new(RecordingFetcher::default());
    ctx.set_fetcher(rec.clone());
    ctx.set_page_url("https://a.example/page".into());

    run(&ctx, &mut interp, "fetch('https://a.example/api');");

    let requests = rec.requests.borrow();
    assert_eq!(requests.len(), 1, "one request recorded");
    let headers = &requests[0];
    assert_eq!(
        header(headers, "origin").as_deref(),
        Some("https://a.example")
    );
    assert_eq!(
        header(headers, "referer").as_deref(),
        Some("https://a.example/page")
    );
}

#[test]
fn cross_origin_fetch_sends_origin_only_referrer() {
    let (ctx, mut interp) = setup();
    let rec = Rc::new(RecordingFetcher::default());
    ctx.set_fetcher(rec.clone());
    ctx.set_page_url("https://a.example/deep/page".into());

    run(&ctx, &mut interp, "fetch('https://b.example/api');");

    let requests = rec.requests.borrow();
    let headers = &requests[0];
    assert_eq!(
        header(headers, "origin").as_deref(),
        Some("https://a.example")
    );
    assert_eq!(
        header(headers, "referer").as_deref(),
        Some("https://a.example"),
        "cross-origin referrer is trimmed to the origin"
    );
}

#[test]
fn opaque_document_sends_null_origin_and_no_referrer() {
    let (ctx, mut interp) = setup();
    let rec = Rc::new(RecordingFetcher::default());
    ctx.set_fetcher(rec.clone());
    ctx.set_page_url("file:///tmp/local.html".into());

    run(&ctx, &mut interp, "fetch('https://a.example/api');");

    let requests = rec.requests.borrow();
    let headers = &requests[0];
    assert_eq!(header(headers, "origin").as_deref(), Some("null"));
    assert_eq!(header(headers, "referer"), None);
}

/// Reads a fetch result the way a page would: resolves `ok`, rejects `blocked`.
fn fetch_outcome(ctx: &WebContext, interp: &mut Interpreter<'static>, url: &str) -> String {
    run(
        ctx,
        interp,
        &format!(
            "fetch('{url}').then(function(r){{\
               document.getElementById('a').setAttribute('data-out', r.ok ? 'ok' : 'bad');\
             }}, function(){{\
               document.getElementById('a').setAttribute('data-out', 'blocked');\
             }});"
        ),
    );
    let prog = swiftforge_js::parse("document.getElementById('a').getAttribute('data-out')")
        .expect("script parses");
    EventLoop::run(interp, ctx, &prog)
        .expect("script runs")
        .to_string()
}

#[test]
fn a_cross_origin_fetch_without_cors_is_refused() {
    let (ctx, mut interp) = setup();
    ctx.set_fetcher(Rc::new(RecordingFetcher::default()));
    ctx.set_page_url("https://a.example/page".into());

    assert_eq!(
        fetch_outcome(&ctx, &mut interp, "https://b.example/api"),
        "blocked",
        "the body of a cross-origin response must not be readable"
    );
    let console = ctx.state.console.borrow().join("\n");
    assert!(
        console.contains("CORS: fetch to https://b.example/api blocked"),
        "the refusal must be reported: {console}"
    );
}

#[test]
fn a_cross_origin_fetch_allowed_by_the_server_is_readable() {
    let (ctx, mut interp) = setup();
    ctx.set_fetcher(Rc::new(RecordingFetcher::with_cors("https://a.example")));
    ctx.set_page_url("https://a.example/page".into());

    assert_eq!(
        fetch_outcome(&ctx, &mut interp, "https://b.example/api"),
        "ok"
    );
}

#[test]
fn a_wildcard_allow_origin_is_accepted() {
    let (ctx, mut interp) = setup();
    ctx.set_fetcher(Rc::new(RecordingFetcher::with_cors("*")));
    ctx.set_page_url("https://a.example/page".into());

    assert_eq!(
        fetch_outcome(&ctx, &mut interp, "https://b.example/api"),
        "ok"
    );
}

#[test]
fn a_same_origin_fetch_needs_no_cors_header() {
    let (ctx, mut interp) = setup();
    ctx.set_fetcher(Rc::new(RecordingFetcher::default()));
    ctx.set_page_url("https://a.example/page".into());

    assert_eq!(
        fetch_outcome(&ctx, &mut interp, "https://a.example/api"),
        "ok",
        "same-origin responses must not be blocked"
    );
}
