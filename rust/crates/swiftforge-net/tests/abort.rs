//! A request on the wire stops when its caller cancels it (ADR 0056, D7).
//!
//! The loopback server sends its head at once and its body one byte every
//! 100 ms, so a request that is not aborted runs for four seconds.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftforge_net::{FetchError, FetchRequest, Fetcher, UreqFetcher};

/// A server that answers with a 40-byte body, one byte every 100 ms.
fn serve_slow_body() -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr").to_string();
    let handle = std::thread::spawn(move || {
        let Ok((mut socket, _)) = listener.accept() else {
            return;
        };
        let mut head = [0u8; 1024];
        let _ = socket.read(&mut head);
        let _ = socket.write_all(
            b"HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: 40\r\n\r\n",
        );
        let _ = socket.flush();
        for _ in 0..40 {
            // A client that hung up ends the exchange early.
            if socket.write_all(b"a").is_err() {
                return;
            }
            let _ = socket.flush();
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    (addr, handle)
}

#[test]
fn a_cancelled_request_stops_while_its_body_arrives() {
    let (addr, server) = serve_slow_body();
    let cancel = Arc::new(AtomicBool::new(false));
    let request =
        FetchRequest::get(format!("http://{addr}/slow")).with_cancel(cancel.clone());

    let flag = cancel.clone();
    let setter = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        flag.store(true, Ordering::SeqCst);
    });
    let start = Instant::now();
    let outcome = UreqFetcher::new().fetch_request(&request);
    let elapsed = start.elapsed();
    setter.join().expect("the setter finishes");

    assert!(
        matches!(outcome, Err(FetchError::Cancelled)),
        "a cancelled request must report a cancellation, got {outcome:?}"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "the request ran on to the end of the body ({elapsed:?})"
    );
    // The server notices the hung-up client, or ends on its own; either way the
    // test does not wait for the whole body.
    let _ = server.join();
}

/// A group that is cancelled before its requests start never puts them on the
/// wire, and what was in flight reports cancelled.
#[test]
fn a_cancelled_group_reports_cancelled_and_hands_its_flag_to_the_transport() {
    use swiftforge_net::broker::ResourceKind;
    use swiftforge_net::{LoadGroup, LoadOutcome, ResourceRequest, ResourceScheduler};
    use std::sync::Mutex;

    let group = LoadGroup::new();
    let seen = Mutex::new(Vec::new());
    let requests = vec![
        ResourceRequest::get("https://a.example/1.png", ResourceKind::Image),
        ResourceRequest::get("https://a.example/2.png", ResourceKind::Image),
    ];
    // Cancel while the first request is on the wire.
    let worker_group = group.clone();
    let requests_for_dispatch = requests.clone();
    let dispatch = |request: &ResourceRequest| {
        seen.lock().unwrap().push(request.cancel.is_some());
        worker_group.cancel();
        Ok(swiftforge_net::Response {
            status: 200,
            url: request.url.clone(),
            headers: Vec::new(),
            body: requests_for_dispatch[0].url.clone().into_bytes(),
        })
    };
    let outcomes = ResourceScheduler::new(1, 6).load(&dispatch, requests, &group);
    assert!(
        outcomes
            .iter()
            .all(|outcome| matches!(outcome, LoadOutcome::Cancelled)),
        "a cancelled group reports every request cancelled: {outcomes:?}"
    );
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        &[true],
        "the one request that ran carried the group's flag"
    );
}
