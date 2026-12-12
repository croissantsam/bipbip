#![cfg(all(feature = "ureq", feature = "http2"))]
//! A name is resolved by DNS over HTTPS, and the address the endpoint answers
//! is the one the request goes to.
//!
//! The proof has three parts, and none of them can pass on its own:
//!
//! - the DoH endpoint (a loopback TLS server) receives a `POST /dns-query` with
//!   an `application/dns-message` body, and the question in that body names
//!   `doh-only.test`;
//! - the endpoint answers `127.0.0.1`, which is where the target server
//!   listens;
//! - the target server receives the request. Its name does not exist anywhere
//!   else, so no platform lookup could have put it there.
//!
//! The second test drives the same path from `SF_DOH` and `SF_DOH_ROOT`, which
//! is how the shell turns DoH on.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use swiftforge_net::{Fetcher, RedirectPolicy, UreqFetcher};

const BODY: &[u8] = b"<p>resolved by DoH</p>";
/// The name only the DoH endpoint knows.
const NAME: &str = "doh-only.test";

#[test]
fn a_name_is_resolved_by_the_doh_endpoint_and_its_address_is_used() {
    let (cert_der, key_der) = self_signed();
    let (target_port, target_rx) = serve_target();
    let (doh_port, doh_rx) = serve_doh(cert_der.clone(), key_der);

    let endpoint = format!("https://127.0.0.1:{doh_port}/dns-query");
    let fetcher = UreqFetcher::with_chain_timeout(Duration::from_secs(10))
        .with_doh_trusting_endpoint_root(&endpoint, cert_der)
        .expect("a loopback DoH endpoint is usable");
    assert!(fetcher.uses_doh(), "the fetcher knows it resolves by DoH");

    // The target port is the one the DoH answer will carry.
    let url = format!("http://{NAME}:{target_port}/page");
    let response = fetcher
        .fetch(&url, RedirectPolicy::default())
        .expect("the name resolves and the request lands");
    assert_eq!(response.body, BODY);

    let (head, answered_name) = doh_rx.recv().expect("the endpoint saw the question");
    assert!(
        head.starts_with("POST /dns-query HTTP/1.1\r\n"),
        "the endpoint is asked with the RFC 8484 method and path, saw {head:?}"
    );
    let head_lower = head.to_ascii_lowercase();
    assert!(
        head_lower.contains("content-type: application/dns-message"),
        "the question is a DNS message, saw {head:?}"
    );
    assert_eq!(answered_name, NAME);

    let target_head = target_rx.recv().expect("the target saw the request");
    assert!(
        target_head.starts_with("GET /page HTTP/1.1\r\n"),
        "the request went to the resolved address, saw {target_head:?}"
    );
    let target_lower = target_head.to_ascii_lowercase();
    assert!(
        target_lower.contains(&format!("host: {NAME}:{target_port}")),
        "the Host header keeps the name the page used, saw {target_head:?}"
    );
}

/// The same resolution, from the two environment variables the shell sets.
///
/// This file's other test builds the fetcher with `with_chain_timeout`, which
/// reads no environment, so the two can run at once.
#[test]
fn the_endpoint_comes_from_the_environment() {
    let (cert_der, key_der) = self_signed();
    let (target_port, target_rx) = serve_target();
    let (doh_port, doh_rx) = serve_doh(cert_der.clone(), key_der);

    let root_path = std::env::temp_dir().join(format!("sf-doh-root-{}.der", std::process::id()));
    std::fs::write(&root_path, &cert_der).expect("write the test root");
    let endpoint = format!("https://127.0.0.1:{doh_port}/dns-query");
    std::env::set_var("SF_DOH", &endpoint);
    std::env::set_var("SF_DOH_ROOT", &root_path);

    let fetcher = UreqFetcher::new();
    assert!(
        fetcher.uses_doh(),
        "SF_DOH must configure the resolver the shell builds"
    );
    let url = format!("http://{NAME}:{target_port}/page");
    let response = fetcher
        .fetch(&url, RedirectPolicy::default())
        .expect("the environment's endpoint resolves the name");
    assert_eq!(response.body, BODY);

    std::env::remove_var("SF_DOH");
    std::env::remove_var("SF_DOH_ROOT");
    let _ = std::fs::remove_file(root_path);

    let (head, answered_name) = doh_rx.recv().expect("the endpoint saw the question");
    assert!(head.starts_with("POST /dns-query HTTP/1.1\r\n"));
    assert_eq!(answered_name, NAME);
    let target_head = target_rx.recv().expect("the target saw the request");
    assert!(target_head.starts_with("GET /page HTTP/1.1\r\n"));
}

/// A certificate for `127.0.0.1`, and its key, both in DER.
fn self_signed() -> (Vec<u8>, Vec<u8>) {
    let key = rcgen::KeyPair::generate().expect("a test key");
    let params = rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()])
        .expect("certificate params");
    let cert = params.self_signed(&key).expect("a self-signed certificate");
    (cert.der().to_vec(), key.serialize_der())
}

/// A plain HTTP server on loopback; it answers `BODY` and records its request.
fn serve_target() -> (u16, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind target");
    let port = listener.local_addr().expect("target address").port();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("the target accepts one request");
        let (head, _) = read_request(&mut stream);
        let _ = sender.send(head);
        let mut response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\n\r\n",
            BODY.len()
        )
        .into_bytes();
        response.extend_from_slice(BODY);
        let _ = stream.write_all(&response);
        let _ = stream.flush();
        let _ = stream.shutdown(Shutdown::Write);
    });
    (port, receiver)
}

/// A DoH endpoint over TLS: one `POST /dns-query`, answered with `127.0.0.1`.
fn serve_doh(cert_der: Vec<u8>, key_der: Vec<u8>) -> (u16, mpsc::Receiver<(String, String)>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind DoH endpoint");
    let port = listener.local_addr().expect("DoH address").port();
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("tls versions")
            .with_no_client_auth()
            .with_single_cert(
                vec![rustls::pki_types::CertificateDer::from(cert_der)],
                rustls::pki_types::PrivateKeyDer::Pkcs8(key_der.into()),
            )
            .expect("a server certificate");
        let config = Arc::new(config);

        let (stream, _) = listener.accept().expect("the endpoint accepts one query");
        let connection =
            rustls::ServerConnection::new(config).expect("the endpoint speaks TLS");
        let mut tls = rustls::StreamOwned::new(connection, stream);
        let (head, body) = read_request(&mut tls);
        let _ = sender.send((head, question_name(&body)));
        assert_eq!(
            question_name(&body),
            NAME,
            "the endpoint must be asked for the name the page uses"
        );

        let answer = dns_answer(&body, [127, 0, 0, 1]);
        let mut response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/dns-message\r\ncontent-length: {}\r\n\r\n",
            answer.len()
        )
        .into_bytes();
        response.extend_from_slice(&answer);
        let _ = tls.write_all(&response);
        let _ = tls.flush();
        let _ = tls.sock.shutdown(Shutdown::Write);
    });
    (port, receiver)
}

/// One HTTP/1.1 request: its head and its body, by `Content-Length`.
fn read_request(stream: &mut impl Read) -> (String, Vec<u8>) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break position + 4;
        }
        let read = stream.read(&mut chunk).expect("read a request");
        assert!(read > 0, "the connection closed before a request arrived");
        buffer.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if !name.eq_ignore_ascii_case("content-length") {
                return None;
            }
            value.trim().parse::<usize>().ok()
        })
        .unwrap_or(0);
    while buffer.len() < head_end + length {
        let read = stream.read(&mut chunk).expect("read a body");
        assert!(read > 0, "the connection closed inside the body");
        buffer.extend_from_slice(&chunk[..read]);
    }
    (head, buffer[head_end..head_end + length].to_vec())
}

/// The name a DNS question asks for, as `a.b.c`.
fn question_name(message: &[u8]) -> String {
    let mut labels = Vec::new();
    let mut offset = 12;
    while message.get(offset).copied().unwrap_or(0) != 0 {
        let length = message[offset] as usize;
        let label = &message[offset + 1..offset + 1 + length];
        labels.push(String::from_utf8_lossy(label).into_owned());
        offset += 1 + length;
    }
    labels.join(".")
}

/// A DNS answer: the question echoed back, and one `A` record for it.
fn dns_answer(query: &[u8], ip: [u8; 4]) -> Vec<u8> {
    let mut question_end = 12;
    while query[question_end] != 0 {
        question_end += 1 + query[question_end] as usize;
    }
    question_end += 1 + 4;

    let mut out = Vec::new();
    out.extend_from_slice(&query[0..2]);
    // A response, recursion desired and available, no error.
    out.extend_from_slice(&[0x81, 0x80]);
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&query[12..question_end]);
    // The answer's name is a pointer to the question's name.
    out.extend_from_slice(&[0xc0, 0x0c]);
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&60u32.to_be_bytes());
    out.extend_from_slice(&4u16.to_be_bytes());
    out.extend_from_slice(&ip);
    out
}
