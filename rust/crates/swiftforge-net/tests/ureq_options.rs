#![cfg(feature = "ureq")]
//! The real HTTP client can send a CORS preflight, offline: a loopback server
//! records what it received.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

use swiftforge_net::{FetchRequest, Fetcher, Method, UreqFetcher};

/// A one-shot loopback server: it answers the next request with `response` and
/// hands back the bytes it received.
fn once(response: &'static [u8]) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr").to_string();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut request = Vec::new();
        let mut buf = [0u8; 2048];
        // Read until the end of the head; a bodyless request ends there.
        loop {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    request.extend_from_slice(&buf[..n]);
                    if request.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = stream.write_all(response);
        let _ = stream.flush();
        String::from_utf8_lossy(&request).into_owned()
    });
    (addr, handle)
}

#[test]
fn the_http_client_sends_an_options_preflight() {
    let (addr, server) = once(
        b"HTTP/1.1 204 No Content\r\n\
          access-control-allow-origin: https://a.example\r\n\
          access-control-allow-methods: PUT\r\n\
          content-length: 0\r\n\r\n",
    );

    let mut req = FetchRequest::new(format!("http://{addr}/api"), Method::Options);
    req.origin = Some(swiftforge_origin::Origin::parse("https://a.example").expect("origin"));
    req.extra_headers.push((
        "access-control-request-method".to_string(),
        "PUT".to_string(),
    ));

    let response = UreqFetcher::new()
        .fetch_request(&req)
        .expect("the preflight is sent");
    let received = server.join().expect("server thread").to_lowercase();

    assert!(
        received.starts_with("options /api http/1.1"),
        "the client did not send an OPTIONS: {received}"
    );
    assert!(
        received.contains("origin: https://a.example"),
        "the preflight must carry the document's origin: {received}"
    );
    assert!(
        received.contains("access-control-request-method: put"),
        "the preflight must name the method: {received}"
    );
    assert_eq!(response.status, 204, "the answer reaches the caller");
    assert!(
        response.headers.iter().any(|(name, value)| name
            .eq_ignore_ascii_case("access-control-allow-methods")
            && value.contains("PUT")),
        "the answer's headers reach the caller: {:?}",
        response.headers
    );
}

#[test]
fn the_http_client_sends_a_put_with_its_body() {
    let (addr, server) = once(
        b"HTTP/1.1 200 OK\r\n\
          content-type: text/plain\r\n\
          access-control-allow-origin: *\r\n\
          content-length: 2\r\n\r\nok",
    );

    let mut req = FetchRequest::new(format!("http://{addr}/api"), Method::Put);
    req.body = Some(b"hi".to_vec());
    req.content_type = Some("text/plain;charset=UTF-8".to_string());

    let response = UreqFetcher::new().fetch_request(&req).expect("the PUT is sent");
    let received = server.join().expect("server thread").to_lowercase();

    assert!(
        received.starts_with("put /api http/1.1"),
        "the client did not send a PUT: {received}"
    );
    assert!(
        received.contains("content-type: text/plain;charset=utf-8"),
        "the body type travels: {received}"
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.into_resource().text(), "ok");
}
