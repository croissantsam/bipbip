//! `connect-src`: a destination the document may not reach is never contacted.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_net::csp::ConnectPolicy;
use swiftforge_net::{FetchError, FetchRequest, Fetcher, RedirectPolicy, Response};
use swiftforge_webapi::{EventLoop, WebContext};

#[derive(Default)]
struct RecordingFetcher {
    urls: RefCell<Vec<String>>,
}

impl Fetcher for RecordingFetcher {
    fn fetch(&self, url: &str, _policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.urls.borrow_mut().push(url.to_string());
        Ok(Response {
            status: 200,
            url: url.to_string(),
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: b"{\"ok\":true}".to_vec(),
        })
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.urls.borrow_mut().push(req.url.clone());
        Ok(Response {
            status: 200,
            url: req.url.clone(),
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: b"{\"ok\":true}".to_vec(),
        })
    }
}

fn setup(
    policy: &str,
    fetcher: Rc<RecordingFetcher>,
) -> (WebContext, Interpreter<'static>) {
    let parsed = parse("<div id='a'></div>");
    let dom = Rc::new(RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    // Order matters: `location` is created by `install_globals`.
    ctx.set_page_url("https://a.example/page.html".to_string());
    ctx.state.connect_policy.borrow_mut().clone_from(&ConnectPolicy::parse(policy));
    ctx.set_fetcher(fetcher);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

#[test]
fn a_fetch_to_a_refused_destination_is_never_made() {
    let fetcher = Rc::new(RecordingFetcher::default());
    let (ctx, mut interp) = setup("connect-src 'self'", fetcher.clone());
    run(
        &ctx,
        &mut interp,
        "fetch('https://api.test/x').catch(function (e) { document.getElementById('a').setAttribute('data-err', String(e)); })",
    );

    assert!(
        fetcher.urls.borrow().is_empty(),
        "the refused destination was contacted: {:?}",
        fetcher.urls.borrow()
    );
    let console = ctx.state.console.borrow().join("\n");
    assert!(
        console.contains("CSP: fetch blocked by connect-src (https://api.test/x)"),
        "the refusal must be reported: {console}"
    );
    assert_eq!(
        ctx.state
            .dom
            .borrow()
            .descendants(ctx.state.dom.borrow().root())
            .into_iter()
            .filter_map(|id| ctx
                .state
                .dom
                .borrow()
                .node(id)
                .attributes()
                .get("data-err")
                .map(|v| v.to_string()))
            .next()
            .unwrap_or_default(),
        "TypeError: Failed to fetch",
        "a blocked fetch is a rejected promise"
    );
}

#[test]
fn a_fetch_to_an_allowed_destination_is_made() {
    let fetcher = Rc::new(RecordingFetcher::default());
    let (ctx, mut interp) = setup("connect-src 'self'", fetcher.clone());
    run(&ctx, &mut interp, "fetch('https://a.example/api')");

    assert_eq!(fetcher.urls.borrow().as_slice(), ["https://a.example/api"]);
    assert!(
        !ctx.state.console.borrow().iter().any(|m| m.contains("connect-src")),
        "nothing to report"
    );
}

#[test]
fn a_document_without_a_connect_policy_is_unrestricted() {
    let fetcher = Rc::new(RecordingFetcher::default());
    let (ctx, mut interp) = setup("script-src 'none'", fetcher.clone());
    run(&ctx, &mut interp, "fetch('https://api.test/x')");

    assert_eq!(fetcher.urls.borrow().as_slice(), ["https://api.test/x"]);
}
