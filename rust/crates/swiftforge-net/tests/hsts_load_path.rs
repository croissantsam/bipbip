#![cfg(all(feature = "http2", feature = "ureq"))]
//! HSTS must reach the engine's own transport, not only the wrapper fetcher.
//!
//! Why this exists: `HstsFetcher` honoured a pin, but every real load path — the
//! document, its subresources, a script `fetch`, a stream, a download — builds a
//! bare `UreqFetcher`. A pin only the wrapper knew about changed nothing for a
//! page, so the HSTS row of `parity.md` kept "applied at load time" as missing.
//!
//! The server below speaks TLS only and offers `h2`: a cleartext request to its
//! port cannot be answered, because the bytes of an HTTP/1.1 request head are not
//! a TLS handshake. An answer therefore proves the `http` URL was upgraded before
//! it left, and the recorded paths say which requests the server actually saw.

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use swiftforge_net::{Fetcher, RedirectPolicy, UreqFetcher};

const STS: &str = "max-age=86400; includeSubDomains";

#[test]
fn a_plain_http_url_is_upgraded_on_the_load_path_after_the_header() {
    let server = serve();
    let fetcher = UreqFetcher::with_chain_timeout(Duration::from_secs(10))
        .with_extra_root_der(server.cert_der.clone())
        .expect("the test certificate is a usable root");

    let first = fetcher
        .fetch(
            &format!("https://127.0.0.1:{}/", server.port),
            RedirectPolicy::default(),
        )
        .expect("the https document answers");
    assert_eq!(first.status, 200, "the header is read off a real answer");
    assert!(
        fetcher.hsts_pinned("127.0.0.1"),
        "a response over https pinned its host"
    );

    // A link that names `http` on the pinned host. A cleartext request would
    // meet a TLS server and fail; only the upgrade can reach it.
    let second = fetcher
        .fetch(
            &format!("http://127.0.0.1:{}/next", server.port),
            RedirectPolicy::default(),
        )
        .expect("the pinned host is reached over https, never in the clear");
    assert_eq!(
        second.url,
        format!("https://127.0.0.1:{}/next", server.port),
        "the answer carries the upgraded URL, not the one the link named"
    );
    assert_eq!(String::from_utf8_lossy(&second.body), "upgraded");

    // One connection, two requests: the server saw both as https.
    let seen = server.seen.lock().expect("recorded requests").clone();
    assert_eq!(seen, ["/", "/next"]);
}

struct HstsServer {
    port: u16,
    cert_der: Vec<u8>,
    seen: Arc<Mutex<Vec<String>>>,
}

/// A loopback server that answers `GET /` with `Strict-Transport-Security` and
/// `GET /next` with a body, over TLS and `h2` only.
fn serve() -> HstsServer {
    let key = rcgen::KeyPair::generate().expect("a test key");
    let params =
        rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()]).expect("certificate params");
    let cert = params.self_signed(&key).expect("a self-signed certificate");
    let cert_der = cert.der().to_vec();
    let key_der = key.serialize_der();

    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&seen);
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

            while let Ok((tcp, _)) = listener.accept().await {
                let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config.clone()));
                let Ok(tls) = acceptor.accept(tcp).await else {
                    continue;
                };
                let Ok(mut connection) = h2::server::handshake(tls).await else {
                    continue;
                };
                while let Some(accepted) = connection.accept().await {
                    let Ok((request, mut respond)) = accepted else {
                        break;
                    };
                    let path = request.uri().path().to_string();
                    recorded
                        .lock()
                        .expect("recorded requests")
                        .push(path.clone());
                    let mut builder = http::Response::builder()
                        .status(200)
                        .header("content-type", "text/plain");
                    if path == "/" {
                        builder = builder.header("strict-transport-security", STS);
                    }
                    let response = builder.body(()).expect("a response");
                    let mut send = respond.send_response(response, false).expect("send head");
                    let body: &[u8] = if path == "/" { b"" } else { b"upgraded" };
                    send.send_data(bytes::Bytes::copy_from_slice(body), true)
                        .expect("send body");
                }
            }
        });
    });

    HstsServer {
        port: port_rx.recv().expect("the port"),
        cert_der,
        seen,
    }
}
