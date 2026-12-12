#![cfg(feature = "ureq")]
//! A configured proxy carries every hop.
//!
//! The proxy here is a loopback server, and the target host does not exist
//! (`a.invalid` never resolves). A request that answers therefore proves two
//! things at once: the proxy was used, and the engine did not try to resolve
//! the target itself — the proxy is the one that would have done it.
//!
//! The transport tunnels a plain `http` hop with `CONNECT` (the same shape it
//! uses for `https`), so the proxy answers the tunnel and then reads the
//! request inside it.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;

use swiftforge_net::{Fetcher, RedirectPolicy, UreqFetcher};

/// A loopback proxy that accepts one tunnel and answers its request.
///
/// Returns its address and a receiver for the request heads it read.
fn proxy(body: &'static [u8]) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let address = format!("http://{}", listener.local_addr().expect("local addr"));
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let connect = read_head(&mut stream);
        let _ = sender.send(connect);
        // A tunnel: the proxy agrees, then the client sends its request inside.
        let _ = stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
        let _ = stream.flush();
        let inner = read_head(&mut stream);
        let _ = sender.send(inner);
        let mut response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend_from_slice(body);
        let _ = stream.write_all(&response);
        let _ = stream.flush();
        let _ = stream.shutdown(Shutdown::Write);
    });
    (address, receiver)
}

fn read_head(stream: &mut TcpStream) -> String {
    let mut request = Vec::new();
    let mut buffer = [0u8; 2048];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&request).into_owned()
}

#[test]
fn a_request_goes_through_the_configured_proxy() {
    let (address, heads) = proxy(b"<p>proxied</p>");

    let fetcher = UreqFetcher::new()
        .with_proxy(&address)
        .expect("a loopback proxy is a valid proxy");
    assert!(fetcher.uses_proxy(), "the fetcher knows it is proxied");

    let response = fetcher
        .fetch("http://a.invalid/page", RedirectPolicy::default())
        .expect("the proxy answers for the target");
    assert_eq!(response.text(), "<p>proxied</p>");

    let connect = heads.recv().expect("the proxy saw the tunnel");
    assert!(
        connect.starts_with("CONNECT a.invalid:80 HTTP/1.1\r\n"),
        "the tunnel names the target host, saw {connect:?}"
    );
    let inner = heads.recv().expect("the proxy saw the request inside the tunnel");
    assert!(
        inner.starts_with("GET /page HTTP/1.1\r\n"),
        "the request inside the tunnel is origin-form, saw {inner:?}"
    );
    let inner = inner.to_ascii_lowercase();
    assert!(
        inner.contains("host: a.invalid"),
        "the target's host travels in the request head, saw {inner:?}"
    );
}

#[test]
fn a_proxy_url_that_is_not_a_proxy_is_refused() {
    assert!(
        UreqFetcher::new().with_proxy("not a proxy").is_err(),
        "an invalid proxy URL is an error, not a silent direct connection"
    );
}
