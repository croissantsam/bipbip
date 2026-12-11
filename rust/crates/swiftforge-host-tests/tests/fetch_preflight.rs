//! CORS preflight: a non-simple cross-origin request is asked for first.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_net::{FetchError, FetchRequest, Fetcher, Method, RedirectPolicy, Response};
use swiftforge_webapi::{EventLoop, WebContext};

/// Answers every request; `allow_origin`/`allow_methods` decide what the answer
/// claims to allow.
#[derive(Default)]
struct Server {
    calls: RefCell<Vec<Method>>,
    bodies: RefCell<Vec<Option<Vec<u8>>>>,
    allow_origin: RefCell<Option<String>>,
    allow_methods: RefCell<Option<String>>,
}

impl Fetcher for Server {
    fn fetch(&self, _url: &str, _policy: RedirectPolicy) -> Result<Response, FetchError> {
        Err(FetchError::Transport("tests use fetch_request".into()))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.calls.borrow_mut().push(req.method.clone());
        self.bodies.borrow_mut().push(req.body.clone());
        let mut headers = vec![("content-type".to_string(), "text/plain".to_string())];
        if let Some(origin) = self.allow_origin.borrow().clone() {
            headers.push(("access-control-allow-origin".to_string(), origin));
        }
        if let Some(methods) = self.allow_methods.borrow().clone() {
            headers.push(("access-control-allow-methods".to_string(), methods));
        }
        Ok(Response {
            status: 200,
            url: req.url.clone(),
            headers,
            body: b"hello".to_vec(),
        })
    }
}

fn setup(
    page_url: &str,
    server: Rc<Server>,
) -> (WebContext, Interpreter<'static>) {
    let parsed = parse("<div id='a'></div>");
    let dom = Rc::new(RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    // After `install_globals`: `set_page_url` fills `location`.
    ctx.set_page_url(page_url.to_string());
    ctx.set_fetcher(server);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

#[test]
fn a_simple_get_is_not_preflighted() {
    let server = Rc::new(Server {
        allow_origin: RefCell::new(Some("*".to_string())),
        ..Server::default()
    });
    let (ctx, mut interp) = setup("https://a.example/page.html", server.clone());
    run(&ctx, &mut interp, "fetch('https://api.test/x')");

    assert_eq!(server.calls.borrow().as_slice(), [Method::Get]);
}

#[test]
fn a_cross_origin_put_is_preflighted_and_needs_allow_methods() {
    let server = Rc::new(Server {
        allow_origin: RefCell::new(Some("*".to_string())),
        ..Server::default()
    });
    let (ctx, mut interp) = setup("https://a.example/page.html", server.clone());
    run(
        &ctx,
        &mut interp,
        "fetch('https://api.test/x', { method: 'PUT', body: 'hi' })",
    );

    assert_eq!(
        server.calls.borrow().as_slice(),
        [Method::Options],
        "the PUT must not be sent without an allowing preflight"
    );
    let console = ctx.state.console.borrow().join("\n");
    assert!(
        console.contains(
            "CORS: preflight for PUT https://api.test/x blocked (no Access-Control-Allow-Methods)"
        ),
        "the refusal must be reported: {console}"
    );
}

#[test]
fn a_preflight_that_allows_the_method_lets_the_put_through() {
    let server = Rc::new(Server {
        allow_origin: RefCell::new(Some("https://a.example".to_string())),
        allow_methods: RefCell::new(Some("GET, PUT".to_string())),
        ..Server::default()
    });
    let (ctx, mut interp) = setup("https://a.example/page.html", server.clone());
    run(
        &ctx,
        &mut interp,
        "fetch('https://api.test/x', { method: 'PUT', body: 'hi' })",
    );

    assert_eq!(
        server.calls.borrow().as_slice(),
        [Method::Options, Method::Put],
        "the preflight must be followed by the real request"
    );
    assert!(
        !ctx.state.console.borrow().iter().any(|line| line.contains("CORS")),
        "nothing to report: {:?}",
        ctx.state.console.borrow()
    );
    assert_eq!(
        server.bodies.borrow()[1].as_deref(),
        Some(b"hi".as_slice()),
        "the PUT carries the body the page gave"
    );
}

#[test]
fn a_same_origin_put_skips_the_preflight() {
    let server = Rc::new(Server::default());
    let (ctx, mut interp) = setup("https://a.example/page.html", server.clone());
    run(
        &ctx,
        &mut interp,
        "fetch('https://a.example/api', { method: 'PUT', body: 'hi' })",
    );

    assert_eq!(
        server.calls.borrow().as_slice(),
        [Method::Put],
        "same-origin requests are never preflighted"
    );
}

#[test]
fn an_unknown_method_falls_back_to_get() {
    let server = Rc::new(Server::default());
    let (ctx, mut interp) = setup("https://a.example/page.html", server.clone());
    run(
        &ctx,
        &mut interp,
        "fetch('https://a.example/api', { method: 'TRACE' })",
    );

    assert_eq!(server.calls.borrow().as_slice(), [Method::Get]);
}
