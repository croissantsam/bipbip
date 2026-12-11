//! Mixed content: an `https` document's `fetch` may not reach `http`.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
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
            body: b"{}".to_vec(),
        })
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.urls.borrow_mut().push(req.url.clone());
        Ok(Response {
            status: 200,
            url: req.url.clone(),
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: b"{}".to_vec(),
        })
    }
}

fn setup(page_url: &str, fetcher: Rc<RecordingFetcher>) -> (WebContext, Interpreter<'static>) {
    let parsed = parse("<div id='a'></div>");
    let dom = Rc::new(RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    ctx.set_page_url(page_url.to_string());
    ctx.set_fetcher(fetcher);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

#[test]
fn an_https_document_cannot_fetch_http() {
    let fetcher = Rc::new(RecordingFetcher::default());
    let (ctx, mut interp) = setup("https://a.example/page.html", fetcher.clone());
    run(
        &ctx,
        &mut interp,
        "fetch('http://api.test/x').catch(function (e) { document.getElementById('a').setAttribute('data-err', String(e)); })",
    );

    assert!(
        fetcher.urls.borrow().is_empty(),
        "mixed content was fetched: {:?}",
        fetcher.urls.borrow()
    );
    let console = ctx.state.console.borrow().join("\n");
    assert!(
        console.contains("Mixed content: blocked http://api.test/x"),
        "the block must be reported: {console}"
    );
}

#[test]
fn an_http_document_may_still_fetch_http() {
    let fetcher = Rc::new(RecordingFetcher::default());
    let (ctx, mut interp) = setup("http://a.example/page.html", fetcher.clone());
    run(&ctx, &mut interp, "fetch('http://api.test/x')");

    assert_eq!(fetcher.urls.borrow().as_slice(), ["http://api.test/x"]);
}
