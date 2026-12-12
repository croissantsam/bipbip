#![cfg(feature = "ureq")]
//! A body the server compresses with zstd must reach the engine decompressed,
//! and a body that claims zstd but is not must be an error, not empty text.
//!
//! Why this exists: ureq decodes gzip and brotli itself and has no zstd
//! feature, so before this the engine stored the compressed bytes and every
//! page that negotiated `zstd` rendered as binary noise. The second half of the
//! contract matters as much: a corrupt body is a transport failure, because
//! showing an empty document hides the defect.

mod common;

use swiftforge_net::{Fetcher, RedirectPolicy, UreqFetcher};

fn zstd(bytes: &[u8]) -> Vec<u8> {
    zstd::encode_all(bytes, 3).expect("compress")
}

#[test]
fn a_zstd_body_is_decoded() {
    let page = b"<p>caf\xC3\xA9 au lait, cent fois</p><script>let a = 1;</script>".to_vec();
    let compressed = zstd(&page);
    assert_ne!(compressed, page, "the test body must really be compressed");

    let served = compressed.clone();
    let server = common::Server::serve(1, move |_| {
        common::response(
            "200 OK",
            &[
                ("content-type", "text/html"),
                ("content-encoding", "zstd"),
            ],
            &served,
        )
    });

    let response = UreqFetcher::new()
        .fetch(&server.url("/page"), RedirectPolicy::default())
        .expect("the compressed page is fetched");

    assert_eq!(response.body, page, "the engine gets the decoded bytes");
    assert!(
        response.text().contains("café au lait"),
        "the decoded document reads as text: {:?}",
        response.text()
    );
    // The bytes are decoded now, so the response must not claim otherwise: a
    // reader that trusted the header would decode them a second time.
    assert_eq!(
        response.header("content-encoding"),
        None,
        "the decoded body no longer carries a content-encoding"
    );
}

#[test]
fn a_body_that_claims_zstd_but_is_not_is_an_error() {
    let server = common::Server::serve(1, |_| {
        common::response(
            "200 OK",
            &[
                ("content-type", "text/html"),
                ("content-encoding", "zstd"),
            ],
            b"<p>this is plain text, not zstd</p>",
        )
    });

    let error = UreqFetcher::new()
        .fetch(&server.url("/page"), RedirectPolicy::default())
        .expect_err("a body that does not decode is not a page");

    let message = format!("{error}");
    assert!(
        message.to_ascii_lowercase().contains("zstd"),
        "the failure names the encoding: {message}"
    );
}
