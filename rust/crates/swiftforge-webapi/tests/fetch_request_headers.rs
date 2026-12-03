//! Request headers a page may set through `fetch(url, init)`, and the preflight
//! they trigger when they are not CORS-safelisted.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_net::{FetchError, FetchRequest, Fetcher, Method, RedirectPolicy, Response};
use swiftforge_webapi::{EventLoop, WebContext};

/// Records every request with the headers it carried.
#[derive(Default)]
struct Server {
    calls: RefCell<Vec<(Method, Vec<(String, String)>)>>,
    allow_headers: RefCell<Option<String>>,
    allow_methods: RefCell<Option<String>>,
}

impl Fetcher for Server {
    fn fetch(&self, _url: &str, _policy: RedirectPolicy) -> Result<Response, FetchError> {
        Err(FetchError::Transport("tests use fetch_request".into()))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.calls
            .borrow_mut()
            .push((req.method.clone(), req.extra_headers.clone()));
        let mut headers = vec![
            ("content-type".to_string(), "text/plain".to_string()),
            ("access-control-allow-origin".to_string(), "https://a.example".to_string()),
        ];
        if let Some(list) = self.allow_headers.borrow().clone() {
            headers.push(("access-control-allow-headers".to_string(), list));
        }
        if let Some(list) = self.allow_methods.borrow().clone() {
            headers.push(("access-control-allow-methods".to_string(), list));
        }
        Ok(Response {
            status: 200,
            url: req.url.clone(),
            headers,
            body: b"ok".to_vec(),
        })
    }
}

fn setup(page_url: &str, server: Rc<Server>) -> (WebContext, Interpreter<'static>) {
    let parsed = parse("<div id='a'></div>");
    let dom = Rc::new(RefCell::new(parsed));
    let ctx = Box::leak(Box::new(WebContext::new_with_dom(dom)));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    ctx.set_page_url(page_url.to_string());
    ctx.set_fetcher(server);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

fn header<'a>(call: &'a (Method, Vec<(String, String)>), name: &str) -> Option<&'a str> {
    call.1
        .iter()
        .find(|(header, _)| header.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

#[test]
fn a_safelisted_header_needs_no_preflight() {
    let server = Rc::new(Server::default());
    let (ctx, mut interp) = setup("https://a.example/page.html", server.clone());
    run(
        &ctx,
        &mut interp,
        "fetch('https://api.test/x', { headers: { accept: 'text/plain' } })",
    );

    let calls = server.calls.borrow();
    assert_eq!(calls.len(), 1, "no preflight: {calls:?}");
    assert_eq!(calls[0].0, Method::Get);
    assert_eq!(header(&calls[0], "accept"), Some("text/plain"));
}

#[test]
fn a_custom_header_is_preflighted_and_needs_allow_headers() {
    let server = Rc::new(Server::default());
    let (ctx, mut interp) = setup("https://a.example/page.html", server.clone());
    run(
        &ctx,
        &mut interp,
        "fetch('https://api.test/x', { headers: { 'X-Token': 'secret' } })",
    );

    let calls = server.calls.borrow();
    assert_eq!(calls.len(), 1, "only the preflight may be sent: {calls:?}");
    assert_eq!(calls[0].0, Method::Options);
    assert_eq!(
        header(&calls[0], "access-control-request-method"),
        Some("GET")
    );
    assert_eq!(
        header(&calls[0], "access-control-request-headers"),
        Some("x-token"),
        "the preflight names the header it asks for"
    );
    let console = ctx.state.console.borrow().join("\n");
    assert!(
        console.contains(
            "CORS: preflight for GET https://api.test/x blocked (Access-Control-Allow-Headers does not allow x-token)"
        ),
        "the refusal must name the header: {console}"
    );
}

#[test]
fn a_preflight_that_allows_the_header_lets_the_request_through() {
    let server = Rc::new(Server {
        allow_headers: RefCell::new(Some("X-Token, Accept".to_string())),
        ..Server::default()
    });
    let (ctx, mut interp) = setup("https://a.example/page.html", server.clone());
    run(
        &ctx,
        &mut interp,
        "fetch('https://api.test/x', { headers: { 'x-token': 'secret' } })",
    );

    let calls = server.calls.borrow();
    assert_eq!(calls.len(), 2, "preflight then request: {calls:?}");
    assert_eq!(calls[0].0, Method::Options);
    assert_eq!(calls[1].0, Method::Get);
    assert_eq!(
        header(&calls[1], "x-token"),
        Some("secret"),
        "the real request carries the header"
    );
    assert!(
        !ctx.state.console.borrow().iter().any(|line| line.contains("CORS")),
        "nothing to report: {:?}",
        ctx.state.console.borrow()
    );
}

#[test]
fn a_forbidden_header_cannot_be_set() {
    let server = Rc::new(Server::default());
    let (ctx, mut interp) = setup("https://a.example/page.html", server.clone());
    run(
        &ctx,
        &mut interp,
        "fetch('https://api.test/x', { headers: { cookie: 'session=evil', host: 'evil.test', origin: 'https://evil.test', 'x-ok': '1' } })",
    );

    let calls = server.calls.borrow();
    // `x-ok` is not safelisted, so a preflight comes first and fails.
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, Method::Options);
    assert_eq!(
        header(&calls[0], "access-control-request-headers"),
        Some("x-ok"),
        "only the header the page may set is asked for"
    );
    assert_eq!(header(&calls[0], "cookie"), None);
    assert_eq!(header(&calls[0], "host"), None);
}

#[test]
fn a_non_simple_content_type_is_preflighted() {
    let server = Rc::new(Server::default());
    let (ctx, mut interp) = setup("https://a.example/page.html", server.clone());
    run(
        &ctx,
        &mut interp,
        "fetch('https://api.test/x', { method: 'POST', body: '{}', headers: { 'content-type': 'application/json' } })",
    );

    let calls = server.calls.borrow();
    assert_eq!(calls.len(), 1, "only a preflight: {calls:?}");
    assert_eq!(
        header(&calls[0], "access-control-request-headers"),
        Some("content-type")
    );
}
