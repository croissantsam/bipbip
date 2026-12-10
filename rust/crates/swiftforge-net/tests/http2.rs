#![cfg(feature = "http2")]
//! A server that picks `h2` out of the ALPN list must be spoken to in HTTP/2.
//!
//! Why this exists: the HTTP/1.1 transport advertises no ALPN protocol, so
//! before the HTTP/2 client this request could not be made at all — the server
//! below refuses to speak HTTP/1.1, and answering its framing with HTTP/1.1
//! bytes would not be an answer. The test therefore proves two things at once:
//! the handshake offers `h2`, and the request that follows is an HTTP/2 request
//! the server can read.

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use swiftforge_net::{Fetcher, RedirectPolicy, UreqFetcher};

const BODY: &str = "hello over h2";

#[test]
fn an_https_request_negotiates_http_2_by_alpn() {
    let server = serve_h2_once();
    let fetcher = UreqFetcher::with_chain_timeout(Duration::from_secs(10))
        .with_extra_root_der(server.cert_der.clone())
        .expect("the test certificate is a usable root");
    let url = format!("https://127.0.0.1:{}/page", server.port);

    let response = fetcher
        .fetch(&url, RedirectPolicy::default())
        .expect("an answer over HTTP/2");

    assert_eq!(response.status, 200);
    assert_eq!(response.body, BODY.as_bytes());
    assert_eq!(
        response
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.as_str()),
        Some("text/plain; charset=utf-8")
    );
    // The server only reaches this point if ALPN chose `h2` and the request
    // arrived as HEADERS plus DATA, not as an HTTP/1.1 request line.
    assert_eq!(
        server.seen.lock().expect("recorded requests").as_slice(),
        ["GET /page alpn=h2"]
    );
}

struct H2Server {
    port: u16,
    cert_der: Vec<u8>,
    seen: Arc<Mutex<Vec<String>>>,
}

/// A loopback server that offers only `h2`, answers one request, and records
/// what the client sent.
fn serve_h2_once() -> H2Server {
    let key = rcgen::KeyPair::generate().expect("a test key");
    let params =
        rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()]).expect("certificate params");
    let cert = params.self_signed(&key).expect("a self-signed certificate");
    let cert_der = cert.der().to_vec();
    let key_der = key.serialize_der();

    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&seen);
    // The server half of the identity; the other copy is the root the client
    // is told to trust.
    let server_cert = rustls::pki_types::CertificateDer::from(cert_der.clone());

    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(async move {
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let mut config = rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("tls versions")
                .with_no_client_auth()
                .with_single_cert(
                    vec![server_cert],
                    rustls::pki_types::PrivateKeyDer::Pkcs8(key_der.into()),
                )
                .expect("a server certificate");
            config.alpn_protocols = vec![b"h2".to_vec()];

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind loopback");
            port_tx
                .send(listener.local_addr().expect("local addr").port())
                .expect("report the port");

            let (tcp, _) = listener.accept().await.expect("one connection");
            let tls = tokio_rustls::TlsAcceptor::from(Arc::new(config))
                .accept(tcp)
                .await
                .expect("tls handshake");
            let alpn = String::from_utf8_lossy(
                tls.get_ref()
                    .1
                    .alpn_protocol()
                    .expect("the client offered an ALPN list"),
            )
            .into_owned();
            let mut connection = h2::server::handshake(tls)
                .await
                .expect("an h2 client preface");
            while let Some(accepted) = connection.accept().await {
                let (request, mut respond) = accepted.expect("a request");
                recorded.lock().expect("recorded requests").push(format!(
                    "{} {} alpn={alpn}",
                    request.method(),
                    request.uri().path()
                ));
                let response = http::Response::builder()
                    .status(200)
                    .header("content-type", "text/plain; charset=utf-8")
                    .body(())
                    .expect("a response head");
                let mut stream = respond.send_response(response, false).expect("send the head");
                stream.send_data(BODY.into(), true).expect("send the body");
            }
        });
    });

    let port = port_rx.recv().expect("the server's port");
    H2Server {
        port,
        cert_der,
        seen,
    }
}

#[test]
fn two_requests_to_one_authority_share_a_connection() {
    // Why: HTTP/2 exists to carry many requests over one connection. A
    // transport that handshakes per request pays the same cost as HTTP/1.1 and
    // leaves the protocol's main gain on the table. The server counts the
    // connections it accepts, so a second dial fails here.
    let server = serve_h2_for(2);
    let fetcher = UreqFetcher::with_chain_timeout(Duration::from_secs(10))
        .with_extra_root_der(server.cert_der.clone())
        .expect("the test certificate is a usable root");

    let first = fetcher
        .fetch(
            &format!("https://127.0.0.1:{}/one", server.port),
            RedirectPolicy::default(),
        )
        .expect("the first answer over HTTP/2");
    let second = fetcher
        .fetch(
            &format!("https://127.0.0.1:{}/two", server.port),
            RedirectPolicy::default(),
        )
        .expect("the second answer over HTTP/2");

    assert_eq!(first.body, BODY.as_bytes());
    assert_eq!(second.body, BODY.as_bytes());
    assert_eq!(
        server.seen.lock().expect("recorded requests").as_slice(),
        ["GET /one alpn=h2", "GET /two alpn=h2"],
        "both requests reached the server as HTTP/2, in order"
    );
    assert_eq!(
        server.connections.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the second request opened a second connection instead of reusing the first"
    );
}

struct H2SharedServer {
    port: u16,
    cert_der: Vec<u8>,
    seen: Arc<Mutex<Vec<String>>>,
    connections: Arc<std::sync::atomic::AtomicUsize>,
}

/// A loopback server that offers only `h2`, answers `requests` requests in
/// total, and counts every connection it accepted.
fn serve_h2_for(requests: usize) -> H2SharedServer {
    let key = rcgen::KeyPair::generate().expect("a test key");
    let params =
        rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()]).expect("certificate params");
    let cert = params.self_signed(&key).expect("a self-signed certificate");
    let cert_der = cert.der().to_vec();
    let key_der = key.serialize_der();

    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let connections = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let recorded = Arc::clone(&seen);
    let counted = Arc::clone(&connections);
    let server_cert = rustls::pki_types::CertificateDer::from(cert_der.clone());

    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(async move {
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let mut config = rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("tls versions")
                .with_no_client_auth()
                .with_single_cert(
                    vec![server_cert],
                    rustls::pki_types::PrivateKeyDer::Pkcs8(key_der.into()),
                )
                .expect("a server certificate");
            config.alpn_protocols = vec![b"h2".to_vec()];
            let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind loopback");
            port_tx
                .send(listener.local_addr().expect("local addr").port())
                .expect("report the port");

            let remaining = Arc::new(std::sync::atomic::AtomicUsize::new(requests));
            // A second connection is accepted as well, so a client that dials
            // again is counted and fails the assertion instead of hanging.
            loop {
                if remaining.load(std::sync::atomic::Ordering::SeqCst) == 0 {
                    return;
                }
                let (tcp, _) = match listener.accept().await {
                    Ok(accepted) => accepted,
                    Err(_) => return,
                };
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let tls = match acceptor.clone().accept(tcp).await {
                    Ok(tls) => tls,
                    Err(_) => continue,
                };
                let alpn = String::from_utf8_lossy(
                    tls.get_ref()
                        .1
                        .alpn_protocol()
                        .expect("the client offered an ALPN list"),
                )
                .into_owned();
                let mut connection = match h2::server::handshake(tls).await {
                    Ok(connection) => connection,
                    Err(_) => continue,
                };
                // One connection carries both requests. The connection stays
                // open after the last answer, as a real server's does: closing
                // it at once made the client's body read race a TLS EOF.
                while let Some(accepted) = connection.accept().await {
                    let Ok((request, mut respond)) = accepted else {
                        break;
                    };
                    recorded.lock().expect("recorded requests").push(format!(
                        "{} {} alpn={alpn}",
                        request.method(),
                        request.uri().path()
                    ));
                    let response = http::Response::builder()
                        .status(200)
                        .header("content-type", "text/plain; charset=utf-8")
                        .body(())
                        .expect("a response head");
                    let mut stream = respond
                        .send_response(response, false)
                        .expect("send the head");
                    stream.send_data(BODY.into(), true).expect("send the body");
                    remaining.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                }
            }
        });
    });

    let port = port_rx.recv().expect("the server's port");
    H2SharedServer {
        port,
        cert_der,
        seen,
        connections,
    }
}
