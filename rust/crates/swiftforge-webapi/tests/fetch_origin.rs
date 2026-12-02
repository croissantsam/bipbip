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
            headers: vec![("content-type".into(), "application/json".into())],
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
