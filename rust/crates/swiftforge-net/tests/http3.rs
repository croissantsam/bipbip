#![cfg(feature = "http3")]
//! A loopback server that speaks HTTP/3 must be reachable over QUIC.
//!
//! Why this exists: HTTP/3 is a second transport, and a transport is only real
//! once a request it carries is answered. The server advertises `h3` alone in
//! ALPN, so a client that fell back to TCP could not reach it at all — the test
//! therefore proves the QUIC handshake and the HTTP/3 framing, not a feature
//! flag.

use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use swiftforge_net::{Fetcher, FetchRequest, Http3Client, Method, UreqFetcher};

const BODY: &str = "hello over h3";

#[test]
fn a_request_over_http_3_is_answered_on_quic() {
    let server = serve_h3_once();
    let client = Http3Client::with_extra_root_der(server.cert_der.clone())
        .expect("the test certificate is a usable root");
    let url = format!("https://127.0.0.1:{}/page", server.port);

    let answer = client
        .request(&url, Method::Get, &[], Some(Duration::from_secs(10)))
        .expect("the QUIC connection is made")
        .expect("the server agreed to h3 in the handshake");

    assert_eq!(answer.status, 200);
    assert_eq!(answer.body, BODY.as_bytes());
    assert_eq!(
        answer
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.as_str()),
        Some("text/plain")
    );
}

/// The same round trip through the fetcher: a request that asked for HTTP/3 is
/// answered over QUIC, and its bytes reach the engine like any other response.
#[test]
fn a_request_that_asks_for_http_3_goes_over_quic() {
    let server = serve_h3_once();
    let fetcher = UreqFetcher::new()
        .with_extra_root_der(server.cert_der.clone())
        .expect("the test certificate is a usable root");
    let url = format!("https://127.0.0.1:{}/page", server.port);

    let response = fetcher
        .fetch_request(&FetchRequest::get(url).preferring_http3())
        .expect("the QUIC connection answers the fetch");

    assert_eq!(response.status, 200);
    assert_eq!(response.body, BODY.as_bytes());
}

struct H3Server {
    port: u16,
    cert_der: Vec<u8>,
}

/// A loopback QUIC server that answers one HTTP/3 request and stops.
fn serve_h3_once() -> H3Server {
    let key = rcgen::KeyPair::generate().expect("a test key");
    let params =
        rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()]).expect("certificate params");
    let cert = params.self_signed(&key).expect("a self-signed certificate");
    let cert_der = cert.der().to_vec();
    let key_der = key.serialize_der();

    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let server_cert = rustls::pki_types::CertificateDer::from(cert_der.clone());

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
            port_tx
                .send(endpoint.local_addr().expect("local addr").port())
                .expect("report the port");

            let incoming = endpoint.accept().await.expect("one QUIC connection");
            let connection = incoming.await.expect("a QUIC handshake");
            let mut h3 = h3::server::Connection::new(h3_quinn::Connection::new(connection))
                .await
                .expect("an h3 server connection");
            if let Ok(Some(resolver)) = h3.accept().await {
                let (_request, mut stream) = resolver
                    .resolve_request()
                    .await
                    .expect("a resolvable request");
                let response = http::Response::builder()
                    .status(200)
                    .header("content-type", "text/plain")
                    .body(())
                    .expect("a response");
                stream.send_response(response).await.expect("send head");
                stream
                    .send_data(bytes::Bytes::from_static(BODY.as_bytes()))
                    .await
                    .expect("send body");
                stream.finish().await.expect("end the stream");
            }
            // Keep the endpoint (and the socket) open until the client has read
            // the answer; a dropped endpoint would close the connection under it.
            tokio::time::sleep(Duration::from_millis(300)).await;
        });
    });

    H3Server {
        port: port_rx.recv().expect("the port"),
        cert_der,
    }
}
