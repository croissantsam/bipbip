#![cfg(feature = "ureq")]
//! A body the server compresses with brotli must reach the engine decompressed,
//! through the real transport.

mod common;

use std::io::Write;

use swiftforge_net::{Fetcher, RedirectPolicy, UreqFetcher};

fn brotli(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut writer = brotli::CompressorWriter::new(&mut out, 4096, 5, 22);
        writer.write_all(bytes).expect("compress");
    }
    out
}

#[test]
fn a_brotli_body_is_decoded() {
    let page = b"<p>caf\xC3\xA9 au lait, cent fois</p><script>let a = 1;</script>".to_vec();
    let compressed = brotli(&page);
    assert_ne!(compressed, page, "the test body must really be compressed");

    let served = compressed.clone();
    let server = common::Server::serve(1, move |_| {
        common::response(
            "200 OK",
            &[
                ("content-type", "text/html"),
                ("content-encoding", "br"),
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
}
