//! A page's `EventSource` in a renderer process (ADR 0010): the renderer has no
//! network, so the browser opens the live body and sends its bytes down the
//! pipe; the page reads the events one at a time as they arrive.
//!
//! The stream handler here holds the second event until this test has seen the
//! first, so the order is a fact of the test, not a duration.

mod process_support;

use process_support::*;

use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use swiftforge_browser::{SessionQuery, SessionValue};

const PAGE: &str = "<html><body><div id='log'></div>\
     <script>\
       globalThis.seen = [];\
       var source = new EventSource('/events');\
       source.onmessage = function (e) { globalThis.seen.push(e.data); };\
     </script></body></html>";

fn seen(session: &mut swiftforge_browser::Session) -> String {
    match session.query(
        SessionQuery::EvalString("String(globalThis.seen)".into()),
        Duration::from_secs(5),
    ) {
        Ok(SessionValue::Text(text)) => text,
        other => panic!("the page did not answer its events: {other:?}"),
    }
}

fn wait_until(
    session: &mut swiftforge_browser::Session,
    want: &str,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if seen(session) == want {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn an_event_stream_reaches_the_page_one_event_at_a_time() {
    let (release, released) = channel::<()>();
    let held: Arc<Mutex<Receiver<()>>> = Arc::new(Mutex::new(released));
    let handler_held = held.clone();

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.set_stream_handler(Box::new(move |request, sink| {
        assert!(
            request.url.ends_with("/events"),
            "the page asked for an event stream, got {}",
            request.url
        );
        if !sink(b"data: one\n\n") {
            return Ok(());
        }
        // The second event waits for this test: the page must have the first
        // before the second is even written.
        let waiting = handler_held.lock().expect("the gate is not poisoned");
        let _ = waiting.recv_timeout(Duration::from_secs(10));
        sink(b"data: two\n\n");
        Ok(())
    }));

    session
        .load("https://site.test/", PAGE.as_bytes())
        .expect("load");
    let _ = wait_for_frame(&mut session);

    assert!(
        wait_until(&mut session, "one"),
        "the page must receive the first event while the stream is still open, got {:?}",
        seen(&mut session)
    );
    // The second was never written while the page waited for it.
    let _ = release.send(());

    assert!(
        wait_until(&mut session, "one,two"),
        "the page must receive the second event in order, got {:?}",
        seen(&mut session)
    );
}
