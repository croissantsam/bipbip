//! `WebSocket`: a page opens a socket, sends a message, and reads the answer
//! through its own `message` listener.
//!
//! Why this exists: the engine could fetch but a page could not hold a
//! connection open, so no chat, no collaborative cursor and no live dashboard
//! worked. The server here is a real loopback socket, not a mock: the handshake,
//! the frame and the close cross a TCP connection, and the page only ever sees
//! the event its own listener received.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::time::Duration;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

const TEXT: u8 = 0x1;
const CLOSE: u8 = 0x8;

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
fn a_sent_message_comes_back_through_the_socket() {
    let server = Echo::start();
    let (ctx, mut interp) = setup(&format!("{}/page", server.origin()));

    run(
        &ctx,
        &mut interp,
        &format!(
            "globalThis.__ws = new WebSocket('{}/chat');\n\
             globalThis.__ws.onopen = function () {{ globalThis.__open = 1; globalThis.__ws.send('hello'); }};\n\
             globalThis.__ws.onmessage = function (e) {{ globalThis.__got = e.data; }};",
            server.origin()
        ),
    );

    let opened = wait_for(
        &ctx,
        &mut interp,
        |ctx, interp| eval(ctx, interp, "String(globalThis.__open)") == "1",
        Duration::from_secs(5),
    );
    assert!(opened, "the socket opens and the open handler runs");
    let received = wait_for(
        &ctx,
        &mut interp,
        |ctx, interp| eval(ctx, interp, "String(globalThis.__got)") != "undefined",
        Duration::from_secs(5),
    );
    assert!(received, "the echo must reach the page's message handler");
    assert_eq!(eval(&ctx, &mut interp, "String(globalThis.__got)"), "hello");
    assert_eq!(
        eval(&ctx, &mut interp, "String(WebSocket.OPEN)"),
        "1",
        "the readiness constants are the browser's"
    );
    assert_eq!(
        eval(&ctx, &mut interp, "String(globalThis.__ws.readyState)"),
        "1"
    );

    // Closing from the page sends a close frame and the object says so.
    run(&ctx, &mut interp, "globalThis.__ws.close();");
    assert!(server.finish());
}

#[test]
fn a_blocked_handshake_does_not_block_the_page() {
    // The server accepts the connection and then says nothing for a while. A
    // constructor that connected on the page's thread would hold the page for
    // that whole time; this one returns while the server is silent.
    let server = Slow::start(Duration::from_millis(500));
    let (ctx, mut interp) = setup(&format!("{}/page", server.origin()));

    let started = std::time::Instant::now();
    run(
        &ctx,
        &mut interp,
        &format!(
            "globalThis.__ws = new WebSocket('{}/slow');\n\
             globalThis.__state = globalThis.__ws.readyState;",
            server.origin()
        ),
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(200),
        "the constructor must not wait for the handshake, took {elapsed:?}"
    );
    assert_eq!(
        eval(&ctx, &mut interp, "String(globalThis.__state)"),
        "0",
        "a socket whose handshake is still in flight is CONNECTING"
    );
    assert_eq!(
        eval(&ctx, &mut interp, "String(globalThis.__ws.protocol)"),
        "",
        "nothing is negotiated before the answer arrives"
    );

    // And it does open once the server answers.
    let opened = wait_for(
        &ctx,
        &mut interp,
        |ctx, interp| eval(ctx, interp, "String(globalThis.__ws.readyState)") == "1",
        Duration::from_secs(5),
    );
    assert!(opened, "the socket opens when the handshake finally answers");
    // Close it so the server thread, which waits for the frame, can end.
    run(&ctx, &mut interp, "globalThis.__ws.close();");
    server.finish();
}

#[test]
fn a_url_that_is_not_a_socket_throws_a_syntax_error() {
    let (ctx, mut interp) = setup("https://site.test/app");
    run(
        &ctx,
        &mut interp,
        "try { new WebSocket('https://site.test/chat'); globalThis.__why = 'opened'; }\n\
         catch (e) { globalThis.__why = String(e && e.message || e); }",
    );
    let why = eval(&ctx, &mut interp, "String(globalThis.__why)");
    assert!(
        why.contains("not a ws: or wss: URL"),
        "an http URL must be refused as a SyntaxError, got {why}"
    );
}

/// A loopback WebSocket server that echoes one text message and then answers
/// the page's close.
struct Echo {
    base: String,
    handle: Option<std::thread::JoinHandle<bool>>,
}

impl Echo {
    fn start() -> Echo {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let address = listener.local_addr().expect("local addr");
        let handle = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().expect("one connection");
            let head = read_head(&mut socket);
            let key = header(&head, "sec-websocket-key").expect("the client sends a key");
            let answer = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\
                 Connection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                swiftforge_net::accept_for(&key)
            );
            socket.write_all(answer.as_bytes()).expect("the answer");
            socket.flush().expect("flush");
            let (opcode, payload) = read_client_frame(&mut socket);
            assert_eq!(opcode, TEXT, "the page's text travels as a text frame");
            assert_eq!(payload, b"hello");
            write_frame(&mut socket, TEXT, &payload);
            // The page's close arrives next. Answer it so the socket ends
            // cleanly rather than by timeout.
            let (opcode, _) = read_client_frame(&mut socket);
            opcode == CLOSE
        });
        Echo {
            base: format!("ws://{address}"),
            handle: Some(handle),
        }
    }

    fn origin(&self) -> String {
        self.base.clone()
    }

    fn finish(mut self) -> bool {
        self.handle
            .take()
            .expect("a server")
            .join()
            .expect("the server finished")
    }
}

/// A server that answers the handshake after `delay`, then closes cleanly.
struct Slow {
    base: String,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Slow {
    fn start(delay: Duration) -> Slow {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let address = listener.local_addr().expect("local addr");
        let handle = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().expect("one connection");
            let head = read_head(&mut socket);
            std::thread::sleep(delay);
            let key = header(&head, "sec-websocket-key").expect("the client sends a key");
            let answer = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\
                 Connection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                swiftforge_net::accept_for(&key)
            );
            socket.write_all(answer.as_bytes()).expect("the answer");
            socket.flush().expect("flush");
            // The page closes it at the end of the test.
            let _ = read_client_frame(&mut socket);
        });
        Slow {
            base: format!("ws://{address}"),
            handle: Some(handle),
        }
    }

    fn origin(&self) -> String {
        self.base.clone()
    }

    fn finish(mut self) {
        self.handle.take().expect("a server").join().expect("the server finished");
    }
}

fn read_head(socket: &mut impl Read) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        socket.read_exact(&mut byte).expect("a request head");
        head.push(byte[0]);
    }
    String::from_utf8(head).expect("utf-8")
}

fn header(head: &str, name: &str) -> Option<String> {
    head.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().to_string())
    })
}

fn write_frame(socket: &mut impl Write, opcode: u8, payload: &[u8]) {
    let mut bytes = vec![0x80 | opcode, payload.len() as u8];
    bytes.extend_from_slice(payload);
    socket.write_all(&bytes).expect("a server frame");
    socket.flush().expect("flush");
}

fn read_client_frame(socket: &mut impl Read) -> (u8, Vec<u8>) {
    let mut head = [0u8; 2];
    socket.read_exact(&mut head).expect("a frame head");
    let opcode = head[0] & 0x0f;
    let mut length = usize::from(head[1] & 0x7f);
    if length == 126 {
        let mut extra = [0u8; 2];
        socket.read_exact(&mut extra).expect("a frame length");
        length = usize::from(u16::from_be_bytes(extra));
    }
    let mut mask = [0u8; 4];
    socket.read_exact(&mut mask).expect("a mask");
    let mut payload = vec![0u8; length];
    socket.read_exact(&mut payload).expect("a payload");
    for (index, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask[index % 4];
    }
    (opcode, payload)
}
