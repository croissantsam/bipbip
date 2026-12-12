#![cfg(feature = "ureq")]
//! A range request asks for part of a body and the transport carries the
//! header, so a server may answer `206` with only those bytes.

mod common;

use swiftforge_net::{FetchRequest, Fetcher, UreqFetcher};

#[test]
fn a_range_request_answers_only_the_asked_bytes() {
    let server = common::Server::serve(1, |head| {
        let asked = head.to_ascii_lowercase().contains("range: bytes=0-4");
        assert!(asked, "the server must receive the range header: {head}");
        common::response(
            "206 Partial Content",
            &[
                ("content-type", "text/plain"),
                ("content-range", "bytes 0-4/11"),
            ],
            b"hello",
        )
    });

    let request = FetchRequest::get(server.url("/file")).with_header("range", "bytes=0-4");
    let response = UreqFetcher::new()
        .fetch_request(&request)
        .expect("the partial body is fetched");

    assert_eq!(response.status, 206);
    assert_eq!(response.body, b"hello".to_vec());
    assert_eq!(
        response.header("content-range"),
        Some("bytes 0-4/11"),
        "the caller can tell what part it has"
    );
}
