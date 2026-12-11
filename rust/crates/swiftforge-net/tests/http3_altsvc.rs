#![cfg(feature = "http3")]
//! An HTTPS answer that names `h3` in `Alt-Svc` makes the next request to that
//! authority try QUIC.
//!
//! Why this exists: HTTP/3 was in the default build and nothing asked for it,
//! so the transport was dead weight. A site announces HTTP/3 the standard way,
//! with `Alt-Svc`, and a browser then asks over QUIC instead of waiting for an
//! explicit request flag.
//!
//! The two servers share the port on purpose: TCP carries HTTP/2 (the first
//! answer, with the announcement), UDP carries QUIC (the second answer). The
//! bodies differ, so the bytes the second fetch returns say which transport
//! carried it.

use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use swiftforge_net::{Fetcher, RedirectPolicy, UreqFetcher};

const TCP_BODY: &str = "over http/2";
const H3_BODY: &str = "over http/3";

#[test]
fn an_alt_svc_answer_makes_the_next_request_use_http_3() {
    let key = rcgen::KeyPair::generate().expect("a test key");
    let params =
        rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()]).expect("certificate params");
    let cert = params.self_signed(&key).expect("a self-signed certificate");
    let cert_der = cert.der().to_vec();
    let key_der = key.serialize_der();

    // QUIC picks the port first; TCP then listens on the same number.
    let (port_rx, h3_seen) = serve_h3(cert_der.clone(), key_der.clone());
    let port = port_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the QUIC endpoint reports its port");
    let h2_seen = serve_h2(port, cert_der.clone(), key_der);

    let fetcher = UreqFetcher::with_chain_timeout(Duration::from_secs(10))
        .with_extra_root_der(cert_der)
        .expect("the test certificate is a usable root");
    let url = format!("https://127.0.0.1:{port}/page");

    let first = fetcher
        .fetch(&url, RedirectPolicy::default())
        .expect("the first request is answered over HTTP/2");
    assert_eq!(first.text(), TCP_BODY);
    let first_path = h2_seen
        .recv_timeout(Duration::from_secs(5))
        .expect("the HTTP/2 server saw the request");
    assert_eq!(first_path, "/page");

    let second = fetcher
        .fetch(&url, RedirectPolicy::default())
        .expect("the second request is answered");
    assert_eq!(
        second.text(),
        H3_BODY,
        "Alt-Svc must make the next request to this authority go over QUIC"
    );

    let path = h3_seen
        .recv_timeout(Duration::from_secs(5))
        .expect("the QUIC server saw the request");
    assert_eq!(path, "/page", "the request over QUIC names the page's path");
}

/// A loopback QUIC server on `127.0.0.1:0`: it reports its port, answers one
/// HTTP/3 request with `H3_BODY`, and reports the path it received.
fn serve_h3(
    cert_der: Vec<u8>,
    key_der: Vec<u8>,
) -> (mpsc::Receiver<u16>, mpsc::Receiver<String>) {
    let (port_tx, port_rx) = mpsc::channel();
    let (seen_tx, seen_rx) = mpsc::channel();
    let server_cert = rustls::pki_types::CertificateDer::from(cert_der);
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(async move {
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let mut tls = rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("tls versions")
                .with_no_client_auth()
                .with_single_cert(
                    vec![server_cert],
                    rustls::pki_types::PrivateKeyDer::Pkcs8(key_der.into()),
                )
                .expect("a server certificate");
            tls.alpn_protocols = vec![b"h3".to_vec()];
            let quic = quinn::crypto::rustls::QuicServerConfig::try_from(tls)
                .expect("an h3 server config");

            let endpoint =
                quinn::Endpoint::server(quinn::ServerConfig::with_crypto(Arc::new(quic)), {
                    "127.0.0.1:0".parse().expect("a loopback address")
                })
                .expect("bind loopback");
            let port = endpoint.local_addr().expect("local addr").port();
            port_tx.send(port).expect("report the port");

            let incoming = endpoint.accept().await.expect("one QUIC connection");
            let connection = incoming.await.expect("a QUIC handshake");
            let mut h3 = h3::server::Connection::new(h3_quinn::Connection::new(connection))
                .await
                .expect("an h3 server connection");
            if let Ok(Some(resolver)) = h3.accept().await {
                let (request, mut stream) = resolver
                    .resolve_request()
                    .await
                    .expect("a resolvable request");
                let _ = seen_tx.send(request.uri().path().to_string());
                let response = http::Response::builder()
                    .status(200)
                    .header("content-type", "text/plain")
                    .body(())
                    .expect("a response");
                stream.send_response(response).await.expect("send head");
                stream
                    .send_data(bytes::Bytes::from_static(H3_BODY.as_bytes()))
                    .await
                    .expect("send body");
                stream.finish().await.expect("end the stream");
            }
            // The client reads the answer after the server finishes here.
            tokio::time::sleep(Duration::from_millis(300)).await;
        });
    });
    (port_rx, seen_rx)
}

/// A loopback TLS server on `port` that offers only `h2`: it answers one
/// request over HTTP/2 with `Alt-Svc: h3` and `TCP_BODY`.
fn serve_h2(port: u16, cert_der: Vec<u8>, key_der: Vec<u8>) -> mpsc::Receiver<String> {
    let (seen_tx, seen_rx) = mpsc::channel();
    let server_cert = rustls::pki_types::CertificateDer::from(cert_der);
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

            let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
                .await
                .expect("bind TCP on the QUIC port");
            let (tcp, _) = listener.accept().await.expect("one connection");
            let tls = tokio_rustls::TlsAcceptor::from(Arc::new(config))
                .accept(tcp)
                .await
                .expect("tls handshake");
            let mut connection = h2::server::handshake(tls)
                .await
                .expect("an h2 client preface");
            // The connection is driven by this loop: a server that stops
            // polling `accept` stops flushing the answer. It ends when the
            // client drops the connection, which is after the test.
            while let Some(accepted) = connection.accept().await {
                let Ok((request, mut respond)) = accepted else {
                    return;
                };
                let _ = seen_tx.send(request.uri().path().to_string());
                let response = http::Response::builder()
                    .status(200)
                    .header("content-type", "text/plain")
                    .header("alt-svc", format!("h3=\":{port}\"; ma=3600"))
                    .body(())
                    .expect("a response head");
                let mut stream = respond
                    .send_response(response, false)
                    .expect("send the head");
                stream
                    .send_data(bytes::Bytes::from_static(TCP_BODY.as_bytes()), true)
                    .expect("send the body");
            }
        });
    });
    seen_rx
}
