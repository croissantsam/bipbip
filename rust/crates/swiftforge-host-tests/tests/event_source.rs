//! `EventSource`: a page reads a `text/event-stream` body as the server writes
//! it.
//!
//! Why this exists: the transport could read an event stream
//! (`swiftforge-net/tests/sse.rs`) but no page object could ask for one, so no
//! live page worked. The server here is a real loopback socket, and it holds
//! the second event until this test has seen the first: the order the page
//! reports is the order the bytes really arrived in, not the order they were
//! written.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

fn setup(url: &str) -> (WebContext, Interpreter<'static>) {
    let parsed = parse("<div id='a'></div>");
    let dom = Rc::new(RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    ctx.set_page_url(url.into());
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

fn eval(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) -> String {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog)
        .expect("script runs")
        .to_string()
}

/// Run empty tasks until `check` holds or `limit` passes.
fn wait_for(
    ctx: &WebContext,
    interp: &mut Interpreter<'static>,
    check: impl Fn(&WebContext, &mut Interpreter<'static>) -> bool,
    limit: Duration,
) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < limit {
        run(ctx, interp, "");
        if check(ctx, interp) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

#[test]
fn a_page_reads_its_events_one_at_a_time() {
    let server = Events::start();
    let (ctx, mut interp) = setup(&server.page_url());

    run(
        &ctx,
        &mut interp,
        &format!(
            "globalThis.__seen = [];\n\
             globalThis.__opened = 0;\n\
             globalThis.__src = new EventSource('{}/events');\n\
             globalThis.__src.onopen = function () {{ globalThis.__opened = 1; }};\n\
             globalThis.__src.onmessage = function (e) {{ globalThis.__seen.push(e.data); }};",
            server.origin()
        ),
    );

    let opened = wait_for(
        &ctx,
        &mut interp,
        |ctx, interp| eval(ctx, interp, "String(globalThis.__opened)") == "1",
        Duration::from_secs(5),
    );
    assert!(opened, "the body answered and the open handler ran: readyState is \
                     {}", eval(&ctx, &mut interp, "String(globalThis.__src.readyState)"));

    // The first event arrives while the server writes nothing more.
    let first = wait_for(
        &ctx,
        &mut interp,
        |ctx, interp| eval(ctx, interp, "String(globalThis.__seen.length)") == "1",
        Duration::from_secs(5),
    );
    assert!(
        first,
        "the first event reached the page before the server wrote a second one"
    );
    assert_eq!(eval(&ctx, &mut interp, "String(globalThis.__seen[0])"), "one");

    // Now the server may send the rest.
    server.release();
    let second = wait_for(
        &ctx,
        &mut interp,
        |ctx, interp| eval(ctx, interp, "String(globalThis.__seen.length)") == "2",
        Duration::from_secs(5),
    );
    assert!(second, "the second event reached the page too");
    assert_eq!(
        eval(&ctx, &mut interp, "globalThis.__seen.join(',')"),
        "one,two",
        "in the order the server wrote them"
    );

    // The server ends the stream: the page sees `error` and stays closed.
    let closed = wait_for(
        &ctx,
        &mut interp,
        |ctx, interp| eval(ctx, interp, "String(globalThis.__src.readyState)") == "2",
        Duration::from_secs(5),
    );
    assert!(closed, "a stream that ends leaves the source CLOSED");
    assert!(
        server.finish(),
        "the page's request asked for the event stream"
    );
}

#[test]
fn a_url_that_is_not_an_event_stream_is_a_syntax_error() {
    let (ctx, mut interp) = setup("https://site.test/app");
    run(
        &ctx,
        &mut interp,
        "try { new EventSource('ws://site.test/events'); globalThis.__why = 'opened'; }\n\
         catch (e) { globalThis.__why = String(e && e.message || e); }",
    );
    let why = eval(&ctx, &mut interp, "String(globalThis.__why)");
    assert!(
        why.contains("not an http: or https: URL"),
        "a non-http URL must be refused as a SyntaxError, got {why}"
    );
}

/// A loopback server that serves one event stream: `data: one`, then waits for
/// this test to release it, then `data: two`, then the end of the body.
struct Events {
    origin: String,
    release: Sender<()>,
    handle: Option<std::thread::JoinHandle<bool>>,
}

impl Events {
    fn start() -> Events {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let address = listener.local_addr().expect("local addr");
        let (release, released) = channel();
        let handle = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().expect("one connection");
            let head = read_head(&mut socket);
            let asked_for_stream = head.contains("/events");
            let answer = "HTTP/1.1 200 OK\r\n\
                          Content-Type: text/event-stream\r\n\
                          Cache-Control: no-store\r\n\
                          Connection: close\r\n\r\n";
            socket.write_all(answer.as_bytes()).expect("the answer");
            // No `event:` field: the page's `onmessage` receives it.
            socket.write_all(b"data: one\n\n").expect("event one");
            socket.flush().expect("flush");
            // The second event leaves only when the test has seen the first.
            let _ = released.recv_timeout(Duration::from_secs(10));
            let _ = socket.write_all(b"data: two\n\n");
            let _ = socket.flush();
            // End of the body.
            let _ = socket.shutdown(std::net::Shutdown::Both);
            asked_for_stream
        });
        Events {
            origin: format!("http://{address}"),
            release,
            handle: Some(handle),
        }
    }

    fn origin(&self) -> String {
        self.origin.clone()
    }

    fn page_url(&self) -> String {
        format!("{}/page", self.origin)
    }

    fn release(&self) {
        let _ = self.release.send(());
    }

    fn finish(mut self) -> bool {
        self.handle
            .take()
            .expect("a server")
            .join()
            .expect("the server finished")
    }
}

fn read_head(socket: &mut impl Read) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if socket.read_exact(&mut byte).is_err() {
            break;
        }
        head.push(byte[0]);
    }
    String::from_utf8_lossy(&head).into_owned()
}
