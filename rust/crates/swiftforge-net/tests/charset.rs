#![cfg(feature = "ureq")]
//! A document labelled with a legacy charset must reach the parser as text,
//! not as replacement characters.

mod common;

use swiftforge_net::{Fetcher, RedirectPolicy, Response, UreqFetcher};

#[test]
fn a_windows_1252_document_decodes_to_accented_text() {
    let mut page = b"<p>caf".to_vec();
    page.push(0xE9);
    page.extend_from_slice(b" cr");
    page.push(0xE8);
    page.extend_from_slice(b"me</p>");
    let served = page.clone();
    let server = common::Server::serve(1, move |_| {
        common::response(
            "200 OK",
            &[("content-type", "text/html; charset=windows-1252")],
            &served,
        )
    });

    let response = UreqFetcher::new()
        .fetch(&server.url("/page"), RedirectPolicy::default())
        .expect("the labelled page is fetched");
    let resource = response.into_resource();

    assert_eq!(resource.text(), "<p>café crème</p>");
    assert!(
        !resource.text().contains('\u{FFFD}'),
        "a high byte must decode to its letter, not to a replacement: {:?}",
        resource.text()
    );
    assert_eq!(resource.charset.as_deref(), Some("windows-1252"));
}

#[test]
fn a_document_labelled_iso_8859_1_reads_its_high_bytes() {
    let response = Response {
        status: 200,
        url: "http://example.com/".into(),
        headers: vec![("content-type".into(), "text/html; charset=iso-8859-1".into())],
        body: vec![b'c', b'a', b'f', 0xE9],
    };
    assert_eq!(response.into_resource().text(), "café");
}
