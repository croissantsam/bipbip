#![cfg(feature = "ureq")]
//! What a browser needs from a response, against the real HTTP client.
//!
//! Two things a page cannot do without: an error page (4xx/5xx) keeps the body
//! and headers the server sent, so it can be rendered instead of replaced by an
//! empty document; and a `Set-Cookie` set on a redirect is kept, attributed to
//! the host that sent it rather than to the URL the chain started from.
//!
//! The loopback server answers each connection from a fixed list, so the whole
//! exchange is deterministic and offline.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

use swiftforge_net::{
    FetchError, FetchRequest, Fetcher, FetcherBroker, Method, RedirectPolicy, Response, UreqFetcher,
};
use swiftforge_origin::Site;

/// A one-shot-per-reply server: it answers the next connection with the next
/// reply, and hands back every request head it received.
fn serve(replies: &'static [&'static str]) -> (String, thread::JoinHandle<Vec<String>>) {
    serve_owned(replies.iter().map(|r| r.to_string()).collect())
}

/// The `content-length` a request head declares, or 0.
fn content_length(head: &[u8]) -> usize {
    String::from_utf8_lossy(head)
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse().ok())
        .unwrap_or(0)
}

fn serve_owned(replies: Vec<String>) -> (String, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr").to_string();
    let handle = thread::spawn(move || accept_and_answer(listener, &replies, None));
    (addr, handle)
}

/// The same, answering each request only after `pause`: a chain of hops that
/// each finish well within a timeout, but together do not.
fn serve_slow(replies: Vec<String>, pause: Duration) -> (String, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr").to_string();
    let handle = thread::spawn(move || accept_and_answer(listener, &replies, Some(pause)));
    (addr, handle)
}

/// A server that sends its head and then goes silent: the body it announced
/// never comes.
fn serve_head_then_silence(head: String, silence: Duration) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr").to_string();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut buf = [0u8; 2048];
        let _ = stream.read(&mut buf);
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.flush();
        thread::sleep(silence);
    });
    (addr, handle)
}

/// The same, for a reply that must name the address the server was bound to
/// (a redirect to an absolute URL, for instance).
fn serve_for(
    build: impl FnOnce(&str) -> Vec<String> + Send + 'static,
) -> (String, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr").to_string();
    let replies = build(&addr);
    let handle = thread::spawn(move || accept_and_answer(listener, &replies, None));
    (addr, handle)
}

fn accept_and_answer(
    listener: TcpListener,
    replies: &[String],
    pause: Option<Duration>,
) -> Vec<String> {
    // Accepting without blocking, so a client that gives up mid-chain — one cut
    // by its deadline — does not leave this thread waiting for a connection that
    // will never come: an idle server returns what it has seen.
    listener
        .set_nonblocking(true)
        .expect("non-blocking listener");
    let idle = pause.unwrap_or_default() + Duration::from_secs(1);
    let mut seen = Vec::new();
    let mut last = Instant::now();
    while seen.len() < replies.len() {
        let (mut stream, _) = match listener.accept() {
            Ok(accepted) => accepted,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if last.elapsed() >= idle {
                    break;
                }
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            Err(_) => break,
        };
        // Reads on the connection itself stay blocking, however the listener
        // was set.
        let _ = stream.set_nonblocking(false);
        last = Instant::now();
        let reply = &replies[seen.len()];
        let mut request = Vec::new();
        let mut buf = [0u8; 2048];
        // The head, then the body the head announced: reading only up to the
        // blank line would make whether a body arrived depend on how TCP split
        // the request.
        let mut head_end: Option<usize> = None;
        let mut body_len = 0usize;
        loop {
            if let Some(at) = head_end {
                if request.len() >= at + body_len {
                    break;
                }
            }
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    request.extend_from_slice(&buf[..n]);
                    if head_end.is_none() {
                        if let Some(pos) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                            head_end = Some(pos + 4);
                            body_len = content_length(&request[..pos + 4]);
                        }
                    }
                }
                Err(_) => break,
            }
        }
        if let Some(pause) = pause {
            thread::sleep(pause);
        }
        let _ = stream.write_all(reply.as_bytes());
        let _ = stream.flush();
        seen.push(String::from_utf8_lossy(&request).into_owned());
    }
    seen
}

#[test]
fn an_error_page_keeps_its_body_and_its_headers() {
    let (addr, server) = serve(&["HTTP/1.1 404 Not Found\r\n\
         content-type: text/html; charset=utf-8\r\n\
         content-length: 21\r\n\
         connection: close\r\n\r\n\
         <h1>no such page</h1>"]);

    let response = UreqFetcher::new()
        .fetch(&format!("http://{addr}/missing"), RedirectPolicy::default())
        .expect("a 404 is an answer, not a transport failure");
    server.join().expect("server thread");

    assert_eq!(response.status, 404, "the status is the server's");
    assert_eq!(
        response.content_type(),
        "text/html",
        "headers survive: the body is only usable with its type"
    );
    assert_eq!(
        String::from_utf8_lossy(&response.body),
        "<h1>no such page</h1>",
        "the error page's body must reach the engine"
    );
}

#[test]
fn a_304_is_an_answer_not_a_broken_redirect() {
    // No cache to consult, so the engine sees the 304 itself: what it must not
    // see is "redirect without location", which would call a server's valid
    // answer a broken one.
    let (addr, server) = serve(&["HTTP/1.1 304 Not Modified\r\n\
         etag: \"abc\"\r\n\
         connection: close\r\n\r\n"]);
    let response = UreqFetcher::new()
        .fetch(&format!("http://{addr}/cached"), RedirectPolicy::default())
        .expect("a 304 is a response, not a failure");
    server.join().expect("server thread");

    assert_eq!(response.status, 304);
    assert_eq!(response.header("etag"), Some("\"abc\""));
}

#[test]
fn a_cookie_set_on_a_redirect_keeps_the_url_that_set_it() {
    let (addr, server) = serve(&[
        "HTTP/1.1 302 Found\r\n\
         location: /home\r\n\
         set-cookie: session=abc; Path=/\r\n\
         content-length: 0\r\n\
         connection: close\r\n\r\n",
        "HTTP/1.1 200 OK\r\n\
         content-type: text/html\r\n\
         content-length: 2\r\n\
         connection: close\r\n\r\n\
         ok",
    ]);

    let start = format!("http://{addr}/start");
    let (response, cookies) = UreqFetcher::new()
        .fetch_chain(&FetchRequest::get(start.clone()))
        .expect("the chain answers");
    server.join().expect("server thread");

    assert_eq!(response.url, format!("http://{addr}/home"));
    assert_eq!(
        cookies.len(),
        1,
        "the intermediate hop's cookie must survive: {cookies:?}"
    );
    assert_eq!(cookies[0].0, start, "attributed to the URL that sent it");
    assert!(
        cookies[0].1.contains("session=abc"),
        "cookie = {:?}",
        cookies[0].1
    );
}

/// A redirect that sets a session must have it sent on the next hop: a login
/// that posts to one URL and greets the user on the redirect target only works
/// if the jar is consulted again there.
#[test]
fn a_cookie_set_on_a_redirect_is_sent_with_the_next_hop() {
    let (addr, server) = serve(&[
        "HTTP/1.1 302 Found\r\n\
         location: /home\r\n\
         set-cookie: session=abc; Path=/\r\n\
         content-length: 0\r\n\
         connection: close\r\n\r\n",
        "HTTP/1.1 200 OK\r\n\
         content-type: text/html\r\n\
         content-length: 2\r\n\
         connection: close\r\n\r\n\
         ok",
    ]);

    let start = format!("http://{addr}/start");
    let broker = FetcherBroker::new(UreqFetcher::new());
    broker.set_document(&start);
    broker
        .fetch(&start, RedirectPolicy::default())
        .expect("the chain answers");
    let seen = server.join().expect("server thread");

    assert!(
        seen[1].to_lowercase().contains("cookie: session=abc"),
        "the hop after the redirect must carry the cookie it set: {:?}",
        seen[1]
    );
}

/// The cookie follows its host, not the chain: a hop may redirect somewhere
/// else, and the new host is not handed a cookie it never set.
#[test]
fn a_hop_cookie_stays_with_the_host_that_set_it() {
    let (addr, server) = serve_for(|addr| {
        // Asked as `localhost`, answered with a cookie and a redirect to the
        // same server by address: the cookie belongs to `localhost` only.
        vec![
            format!(
                "HTTP/1.1 302 Found\r\n\
                 location: http://{addr}/home\r\n\
                 set-cookie: session=abc; Path=/\r\n\
                 content-length: 0\r\n\
                 connection: close\r\n\r\n"
            ),
            "HTTP/1.1 200 OK\r\n\
             content-type: text/html\r\n\
             content-length: 2\r\n\
             connection: close\r\n\r\n\
             ok"
            .to_string(),
        ]
    });

    let port = addr.rsplit(':').next().expect("port");
    let start = format!("http://localhost:{port}/start");
    let broker = FetcherBroker::new(UreqFetcher::new());
    broker.set_document(&start);
    broker
        .fetch(&start, RedirectPolicy::default())
        .expect("the chain answers");
    let seen = server.join().expect("server thread");

    assert_eq!(seen.len(), 2, "the redirect is followed");
    assert!(
        !seen[1].to_lowercase().contains("cookie:"),
        "127.0.0.1 must not receive localhost's cookie: {:?}",
        seen[1]
    );
}

/// The budget belongs to the chain, not to each hop: three hops that each
/// answer in 300 ms fit a 500 ms budget one at a time and never together.
#[test]
fn a_slow_chain_is_cut_by_one_deadline() {
    let pause = Duration::from_millis(300);
    let budget = Duration::from_millis(500);

    // One slow hop is fine: the budget is not simply too tight for a hop. The
    // budget here is generous on purpose — this assertion is about the hop being
    // slow, not about the deadline, so a loaded machine must not turn it red.
    let (addr, server) = serve_slow(
        vec!["HTTP/1.1 200 OK\r\n\
             content-type: text/plain\r\n\
             content-length: 2\r\n\
             connection: close\r\n\r\n\
             ok"
        .to_string()],
        pause,
    );
    UreqFetcher::with_chain_timeout(Duration::from_secs(2))
        .fetch(&format!("http://{addr}/one"), RedirectPolicy::default())
        .expect("one slow hop fits the budget");
    server.join().expect("server thread");

    // The same pause on every hop of a chain does not: the deadline falls while
    // the second hop is still waiting to answer, so the third is never asked.
    let replies = vec![
        "HTTP/1.1 302 Found\r\n\
         location: /2\r\n\
         content-length: 0\r\n\
         connection: close\r\n\r\n"
            .to_string(),
        "HTTP/1.1 302 Found\r\n\
         location: /3\r\n\
         content-length: 0\r\n\
         connection: close\r\n\r\n"
            .to_string(),
        "HTTP/1.1 200 OK\r\n\
         content-length: 2\r\n\
         connection: close\r\n\r\n\
         ok"
        .to_string(),
    ];
    let whole_chain = pause * replies.len() as u32;
    let (addr, server) = serve_slow(replies, pause);
    let started = Instant::now();
    let err = UreqFetcher::with_chain_timeout(budget)
        .fetch(&format!("http://{addr}/1"), RedirectPolicy::default())
        .expect_err("the chain outlives its budget");
    let took = started.elapsed();
    let seen = server.join().expect("server thread");

    assert!(
        matches!(err, FetchError::Timeout),
        "a spent budget is a timeout, not a transport error: {err:?}"
    );
    // What the chain never got to is the load-proof part: a budget per hop
    // would deliver every hop (each takes 300 ms of its own 500 ms) and ask for
    // the last one, whereas a loaded machine can only make the chain reach
    // fewer hops, never more.
    assert!(
        seen.len() < 3,
        "the chain stopped before its last hop: {} of 3 hops were sent",
        seen.len()
    );
    assert!(
        took >= budget,
        "the chain ran out its whole budget rather than failing early: {took:?}"
    );
    // A coarse belt, not the proof: the deadline falls a full pause before the
    // chain would have ended, so a slow machine has margin before this trips.
    assert!(
        took < whole_chain,
        "cut at its deadline, not after its last hop: {took:?} against {whole_chain:?}"
    );
}

/// The budget covers the body too: a server that sends its headers and then
/// says nothing is out of time, not a broken connection, and the engine is told
/// so instead of waiting for the body.
#[test]
fn a_body_that_never_arrives_is_a_timeout() {
    let (addr, server) = serve_head_then_silence(
        "HTTP/1.1 200 OK\r\n\
         content-type: text/plain\r\n\
         content-length: 100\r\n\
         connection: close\r\n\r\n"
            .to_string(),
        Duration::from_secs(2),
    );
    let started = Instant::now();
    let err = UreqFetcher::with_chain_timeout(Duration::from_millis(300))
        .fetch(&format!("http://{addr}/slow"), RedirectPolicy::default())
        .expect_err("the body never comes");
    let took = started.elapsed();

    assert!(
        matches!(err, FetchError::Timeout),
        "an expired budget is a timeout, not a broken connection: {err:?}"
    );
    assert!(
        took < Duration::from_secs(2),
        "the engine stops at its budget instead of waiting for the server: {took:?}"
    );
    server.join().expect("server thread");
}

/// A budget the clock cannot represent is no deadline, never a panic: the
/// constructor is public, and a caller's absurd value must not stop the engine.
#[test]
fn a_budget_larger_than_the_clock_does_not_panic() {
    let (addr, server) = serve(&["HTTP/1.1 200 OK\r\n\
         content-type: text/plain\r\n\
         content-length: 2\r\n\
         connection: close\r\n\r\n\
         ok"]);
    let response = UreqFetcher::with_chain_timeout(Duration::MAX)
        .fetch(&format!("http://{addr}/"), RedirectPolicy::default())
        .expect("an unrepresentable budget is no deadline, not a panic");
    server.join().expect("server thread");

    assert_eq!(response.status, 200);
}

/// Send `method` with `body` through one redirect and return what the second
/// hop received.
fn after_one_redirect(status: &str, method: Method, body: Option<&str>) -> String {
    let replies = vec![
        format!(
            "HTTP/1.1 {status}\r\nlocation: /next\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        ),
        "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok"
            .to_string(),
    ];
    let (addr, server) = serve_owned(replies);
    let mut req = FetchRequest::new(format!("http://{addr}/start"), method);
    if let Some(body) = body {
        req.body = Some(body.as_bytes().to_vec());
        req.content_type = Some("application/x-www-form-urlencoded".to_string());
    }
    UreqFetcher::new()
        .fetch_request(&req)
        .expect("the chain answers");
    let seen = server.join().expect("server thread");
    seen[1].clone()
}

/// A redirect that is not allowed to change the request must carry it over
/// unchanged: same method, same body, same content type.
#[test]
fn a_307_and_a_302_after_a_put_keep_the_method_and_the_body() {
    let body = "name=buffy";
    for status in [
        "307 Temporary Redirect",
        "308 Permanent Redirect",
        "302 Found",
    ] {
        let hop = after_one_redirect(status, Method::Put, Some(body));
        assert!(
            hop.starts_with("PUT /next HTTP/1.1"),
            "{status} must keep the method: {:?}",
            hop.lines().next()
        );
        assert!(
            hop.to_lowercase()
                .contains("content-type: application/x-www-form-urlencoded"),
            "{status} must keep the content type: {hop:?}"
        );
        assert!(hop.ends_with(body), "{status} must keep the body: {hop:?}");
    }
}

/// Only a hop that lost its body loses the content type: a request the page
/// chose to send without one keeps whatever headers it set.
#[test]
fn a_request_that_never_had_a_body_keeps_its_own_headers() {
    let replies = vec![
        "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok"
            .to_string(),
    ];
    let (addr, server) = serve_owned(replies);
    let mut req = FetchRequest::new(format!("http://{addr}/api"), Method::Get);
    req.content_type = Some("application/json".to_string());
    let _ = UreqFetcher::new()
        .fetch_request(&req)
        .expect("the request is sent");
    let seen = server.join().expect("server thread");

    assert!(
        seen[0]
            .to_lowercase()
            .contains("content-type: application/json"),
        "a bodyless request keeps the headers the page set: {seen:?}"
    );
}

/// The one change a `301`/`302` does make, and the one a `303` always makes: a
/// submission becomes a bodyless `get`, without the content type it no longer
/// has a body for.
#[test]
fn a_302_or_a_303_after_a_post_becomes_a_bodyless_get() {
    let body = "name=buffy";
    for status in ["302 Found", "301 Moved Permanently", "303 See Other"] {
        let hop = after_one_redirect(status, Method::Post, Some(body));
        assert!(
            hop.starts_with("GET /next HTTP/1.1"),
            "{status} must become a GET: {:?}",
            hop.lines().next()
        );
        assert!(!hop.ends_with(body), "{status} must drop the body: {hop:?}");
        assert!(
            !hop.to_lowercase().contains("content-type:"),
            "{status} must drop the content type with it: {hop:?}"
        );
    }
}

/// A transport that follows a redirect itself: it was asked for `a.example` and
/// answered from `b.example`, setting its session on the way.
#[derive(Clone)]
struct RedirectingFetcher;

impl RedirectingFetcher {
    fn final_answer(&self) -> Response {
        Response {
            status: 200,
            url: "https://b.example/home".to_string(),
            headers: vec![("content-type".to_string(), "text/html".to_string())],
            body: b"ok".to_vec(),
        }
    }
}

impl Fetcher for RedirectingFetcher {
    fn fetch(&self, _url: &str, _policy: RedirectPolicy) -> Result<Response, FetchError> {
        Err(FetchError::Transport(
            "tests go through fetch_request".into(),
        ))
    }

    fn fetch_request(&self, _req: &FetchRequest) -> Result<Response, FetchError> {
        Ok(self.final_answer())
    }

    fn fetch_chain(
        &self,
        _req: &FetchRequest,
    ) -> Result<(Response, Vec<(String, String)>), FetchError> {
        Ok((
            self.final_answer(),
            vec![(
                "https://b.example/login".to_string(),
                "session=abc; Path=/".to_string(),
            )],
        ))
    }
}

#[test]
fn the_broker_stores_a_hop_cookie_for_the_host_that_sent_it() {
    let broker = FetcherBroker::new(RedirectingFetcher);
    broker.set_document("https://a.example/start");
    broker
        .fetch("https://a.example/start", RedirectPolicy::default())
        .expect("the chain answers");

    let partition = Site::from_url_str("https://a.example/start");
    let to_b =
        broker.with_jar(|jar| jar.request_header("https://b.example/home", partition.as_ref(), 0));
    let to_a =
        broker.with_jar(|jar| jar.request_header("https://a.example/start", partition.as_ref(), 0));

    assert_eq!(
        to_b.as_deref(),
        Some("session=abc"),
        "the host that set the cookie must receive it"
    );
    assert_eq!(
        to_a, None,
        "the URL the chain was asked for must not receive it"
    );
}
