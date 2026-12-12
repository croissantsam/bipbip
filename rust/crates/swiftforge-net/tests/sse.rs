#![cfg(feature = "ureq")]
//! An event stream has no end: the events must reach the reader as the server
//! writes them, in order.

mod common;

use std::io::BufReader;

use swiftforge_net::{EventStream, UreqFetcher};

#[test]
fn an_event_stream_delivers_three_events_in_order() {
    let server = common::Server::serve_parts(1, |_| {
        let mut parts = vec![common::chunked_head(
            "200 OK",
            &[("content-type", "text/event-stream")],
        )];
        for index in 1..=3 {
            parts.push(common::chunk(
                format!("event: count\ndata: {index}\n\n").as_bytes(),
            ));
        }
        parts.push(common::chunk_end());
        parts
    });

    let response = UreqFetcher::new()
        .open(&server.url("/events"))
        .expect("the stream opens");
    assert_eq!(response.status, 200);
    assert_eq!(
        response.header("content-type"),
        Some("text/event-stream")
    );

    let mut stream = EventStream::new(BufReader::new(response.into_reader()));
    let mut seen = Vec::new();
    while let Some(event) = stream.next_event().expect("the stream stays readable") {
        seen.push(event);
    }

    assert_eq!(seen.len(), 3, "three events arrive");
    assert_eq!(
        seen.iter().map(|event| event.data.as_str()).collect::<Vec<_>>(),
        vec!["1", "2", "3"],
        "in the order the server wrote them"
    );
    assert!(seen.iter().all(|event| event.event == "count"));
}
