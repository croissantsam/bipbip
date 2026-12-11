//! A script `fetch` does not hold the interpreter (ADR 0056, step 2).
//!
//! The transport here is slow and `Send + Sync`, so the only way the statement
//! after `fetch` can run before the answer is for the request to leave this
//! thread.

use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftforge_html::parse;
use swiftforge_js::{Interpreter, Value};
use swiftforge_net::{FetchError, FetchRequest, Fetcher, RedirectPolicy, Response};
use swiftforge_webapi::{EventLoop, WebContext};

/// A transport that takes its time and answers the same body for every URL.
struct Slow {
    delay: Duration,
}

impl Fetcher for Slow {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        std::thread::sleep(self.delay);
        Ok(Response {
            status: 200,
            url: req.url.clone(),
            headers: vec![("content-type".to_string(), "text/plain".to_string())],
            body: b"answer".to_vec(),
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

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) -> Value {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs")
}

fn read(ctx: &WebContext, interp: &mut Interpreter<'static>, name: &str) -> String {
    run(ctx, interp, name).to_string()
}

fn log(ctx: &WebContext, interp: &mut Interpreter<'static>) -> String {
    read(ctx, interp, "window.log")
}

/// The statement after `fetch` runs first; the answer arrives at a later task
/// and its `then` runs then.
#[test]
fn a_statement_after_fetch_runs_before_the_answer() {
    let (ctx, mut interp) = setup();
    let slow = Arc::new(Slow {
        delay: Duration::from_millis(300),
    });
    ctx.set_fetch_dispatch(Arc::new(move |req: &FetchRequest| {
        slow.fetch_request(req)
    }));
    ctx.set_page_url("https://a.example/page".to_string());

    run(
        &ctx,
        &mut interp,
        "window.log = '';\
         fetch('https://a.example/data').then(function (r) { window.log += 'answer'; });\
         window.log += 'after';",
    );

    assert_eq!(
        log(&ctx, &mut interp),
        "after",
        "the statement after fetch ran before the answer"
    );

    // The answer still lands, on the page's thread, at a later pump.
    let deadline = Instant::now() + Duration::from_secs(5);
    while log(&ctx, &mut interp) != "afteranswer" {
        assert!(
            Instant::now() < deadline,
            "the answer never settled the promise"
        );
        std::thread::sleep(Duration::from_millis(5));
        run(&ctx, &mut interp, "");
    }
}

/// An `await fetch` suspends the function that waits, not the script: the
/// statement after the call runs before the answer.
#[test]
fn an_awaited_fetch_does_not_hold_the_script() {
    let (ctx, mut interp) = setup();
    let slow = Arc::new(Slow {
        delay: Duration::from_millis(300),
    });
    ctx.set_fetch_dispatch(Arc::new(move |req: &FetchRequest| {
        slow.fetch_request(req)
    }));
    ctx.set_page_url("https://a.example/page".to_string());

    run(
        &ctx,
        &mut interp,
        "window.log = '';\
         (async function () { await fetch('https://a.example/data'); window.log += 'answer'; })();\
         window.log += 'after';",
    );

    assert_eq!(
        log(&ctx, &mut interp),
        "after",
        "the script waited for an awaited fetch"
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    while log(&ctx, &mut interp) != "afteranswer" {
        assert!(
            Instant::now() < deadline,
            "the awaited fetch never resumed"
        );
        std::thread::sleep(Duration::from_millis(5));
        run(&ctx, &mut interp, "");
    }
}

/// `await fetch(...)` still answers: the pending promise is settled by a pump,
/// and the async function resumes there.
#[test]
fn an_awaited_fetch_answers() {
    let (ctx, mut interp) = setup();
    let slow = Arc::new(Slow {
        delay: Duration::from_millis(50),
    });
    ctx.set_fetch_dispatch(Arc::new(move |req: &FetchRequest| {
        slow.fetch_request(req)
    }));
    ctx.set_page_url("https://a.example/page".to_string());

    run(
        &ctx,
        &mut interp,
        "window.body = '';\
         (async function () { const r = await fetch('https://a.example/data'); window.body = await r.text(); })();",
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    while read(&ctx, &mut interp, "window.body") != "answer" {
        assert!(
            Instant::now() < deadline,
            "the awaited fetch never answered"
        );
        std::thread::sleep(Duration::from_millis(5));
        run(&ctx, &mut interp, "");
    }
}
