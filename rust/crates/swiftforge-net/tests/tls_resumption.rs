#![cfg(feature = "http2")]
//! A second connection to an authority must resume the first one's TLS session.
//!
//! Why this exists: resumption was implicit — it worked only because rustls'
//! default client config keeps an in-memory store, and nothing in the engine
//! said so, so a future change to the config could have dropped it silently.
//! The test observes the *server*: rustls reports whether the handshake it
//! answered was `Full` or `Resumed`, which is the wire fact, not a guess about
//! the client's state.
//!
//! Two connections are needed, so the loopback server answers one request per
//! connection and then closes it: the pooled HTTP/2 connection a browser keeps
//! would otherwise hide the second handshake entirely.

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use swiftforge_net::{Http2Client, Method};

const BODY: &str = "resumed";

#[test]
fn a_second_connection_to_the_same_authority_resumes_the_tls_session() {
    let server = serve_twice();
    let client = Http2Client::with_extra_root_der(server.cert_der.clone())
        .expect("the test certificate is a usable root");
    let url = format!("https://127.0.0.1:{}/page", server.port);

    for hop in 0..2 {
        let answer = client
            .request(&url, Method::Get, &[], None, Some(Duration::from_secs(10)))
            .unwrap_or_else(|e| panic!("hop {hop} failed: {e}"))
            .expect("the server speaks h2 over the loopback TLS connection");
        assert_eq!(answer.status, 200, "hop {hop}");
        assert_eq!(answer.body, BODY.as_bytes(), "hop {hop}");
    }

    let kinds = server.kinds.lock().expect("handshake kinds").clone();
    assert_eq!(kinds.len(), 2, "two connections were made: {kinds:?}");
    assert_eq!(kinds[0], "full", "the first connection cannot resume");
    assert_eq!(
        kinds[1], "resumed",
        "the second connection offered the stored session: {kinds:?}"
    );
}

struct TlsServer {
    port: u16,
    cert_der: Vec<u8>,
    kinds: Arc<Mutex<Vec<String>>>,
}

/// A loopback TLS server that answers two connections, one request each, and
/// records whether each handshake was full or resumed.
fn serve_twice() -> TlsServer {
    let key = rcgen::KeyPair::generate().expect("a test key");
    let params =
        rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()]).expect("certificate params");
    let cert = params.self_signed(&key).expect("a self-signed certificate");
    let cert_der = cert.der().to_vec();
    let key_der = key.serialize_der();

    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let kinds = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&kinds);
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
            // The tickets the client stores for its next connection. Set here
            // rather than left to the default so the test says what it needs.
            config.session_storage = rustls::server::ServerSessionMemoryCache::new(16);

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind loopback");
            port_tx
                .send(listener.local_addr().expect("local addr").port())
                .expect("report the port");

            for _ in 0..2 {
                let (tcp, _) = listener.accept().await.expect("a connection");
                let tls = tokio_rustls::TlsAcceptor::from(Arc::new(config.clone()))
                    .accept(tcp)
                    .await
                    .expect("tls handshake");
                let kind = match tls.get_ref().1.handshake_kind() {
                    Some(rustls::HandshakeKind::Resumed) => "resumed",
                    _ => "full",
                };
                recorded
                    .lock()
                    .expect("handshake kinds")
                    .push(kind.to_string());

                let mut connection = h2::server::handshake(tls)
                    .await
                    .expect("an h2 client preface");
                if let Some(accepted) = connection.accept().await {
                    let (_request, mut respond) = accepted.expect("a request");
                    let response = http::Response::builder()
                        .status(200)
                        .header("content-type", "text/plain")
                        .body(())
                        .expect("a response");
                    let mut send = respond.send_response(response, false).expect("send head");
                    send.send_data(bytes::Bytes::from_static(BODY.as_bytes()), true)
                        .expect("send body");
                }
                // Give the framing a moment to reach the socket, then close:
                // the client must dial a second connection for its next
                // request, which is what makes the handshake visible. Dropping
                // the connection without polling it would cut the response in
                // flight instead.
                // Polling the connection is what writes the queued DATA to the
                // socket; the client asks for nothing more, so this times out
                // after the flush and the drop closes the connection.
                let _ = tokio::time::timeout(Duration::from_millis(200), connection.accept()).await;
            }
        });
    });

    TlsServer {
        port: port_rx.recv().expect("the port"),
        cert_der,
        kinds,
    }
}
