#![cfg(feature = "ureq")]
//! The standard proxy variables are enough: a fetcher built with no explicit
//! choice sends its hops through `HTTPS_PROXY`.
//!
//! This file holds one test on purpose. The variables are process-wide, so a
//! second test in this binary could read the value this one sets; a separate
//! test binary is a separate process, so no other suite is affected.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;

use swiftforge_net::{Fetcher, RedirectPolicy, UreqFetcher};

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
fn a_fetcher_reads_the_proxy_from_the_environment() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let address = format!("http://{}", listener.local_addr().expect("local addr"));
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let connect = read_head(&mut stream);
        let _ = sender.send(connect);
        let _ = stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
        let _ = stream.flush();
        let _ = read_head(&mut stream);
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 2\r\n\r\nok",
        );
        let _ = stream.flush();
        let _ = stream.shutdown(Shutdown::Write);
    });

    // The other variables are cleared so the test says only what it proves.
    std::env::remove_var("ALL_PROXY");
    std::env::remove_var("all_proxy");
    std::env::remove_var("HTTP_PROXY");
    std::env::remove_var("http_proxy");
    std::env::remove_var("NO_PROXY");
    std::env::remove_var("no_proxy");
    std::env::set_var("HTTPS_PROXY", &address);

    let fetcher = UreqFetcher::new();
    assert!(
        fetcher.uses_proxy(),
        "HTTPS_PROXY must reach the transport that builds an agent"
    );
    let response = fetcher
        .fetch("http://env.invalid/page", RedirectPolicy::default())
        .expect("the proxy answers for the target");
    assert_eq!(response.text(), "ok");

    let connect = receiver.recv().expect("the proxy saw the tunnel");
    assert!(
        connect.starts_with("CONNECT env.invalid:80 HTTP/1.1\r\n"),
        "the tunnel names the target host, saw {connect:?}"
    );

    std::env::remove_var("HTTPS_PROXY");
}
