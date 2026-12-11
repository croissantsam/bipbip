//! The brokered path answers a slow subresource off the pump loop (ADR 0056,
//! D1–D3): the browser's workers do the wait, never the tab's message loop.

mod process_support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use process_support::*;
use swiftforge_browser::{ResourceReply, Session};

/// A 1x1 red GIF: a real image, so the renderer decodes it.
const RED_GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\xf0\x00\x00\xff\x00\x00\x00\x00\x00\
!\xf9\x04\x00\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

#[test]
fn a_slow_subresource_does_not_hold_the_pump() {
    let mut session = Session::spawn(command()).expect("spawn renderer");
    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorded = calls.clone();
    session.set_resource_handler(Box::new(move |request| {
        let url = request.url.clone();
        if url.ends_with(".gif") {
            recorded.lock().unwrap().push(url.clone());
            std::thread::sleep(Duration::from_millis(500));
            return Ok(ResourceReply::new("image/gif", RED_GIF.to_vec()));
        }
        Err(format!("no route for {url}"))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <img src='/slow.gif' width='20' height='20'></body></html>",
        )
        .expect("load");

    // The browser meets the request while the handler sleeps. Before ADR 0056
    // the pump that handled `RequestResource` was inside the handler for the
    // whole sleep; now it returns at once and the answer goes out later.
    let mut slowest = Duration::ZERO;
    let deadline = Instant::now() + Duration::from_secs(5);
    while calls.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "the image was never requested");
        let one = Instant::now();
        session.pump(Duration::from_millis(20)).expect("pump");
        slowest = slowest.max(one.elapsed());
    }
    let while_slow = Instant::now();
    while while_slow.elapsed() < Duration::from_millis(250) {
        let one = Instant::now();
        session.pump(Duration::from_millis(20)).expect("pump");
        slowest = slowest.max(one.elapsed());
    }
    assert!(
        slowest < Duration::from_millis(300),
        "a pump waited on the resource handler: the slowest took {slowest:?}"
    );

    // The answer still lands, and the page paints with it.
    let _frame = wait_for_frame(&mut session);
    assert_eq!(
        calls.lock().unwrap().len(),
        1,
        "the browser asked the handler once"
    );
}
