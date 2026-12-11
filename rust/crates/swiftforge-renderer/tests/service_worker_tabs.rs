//! One browser, two tabs: a registration one tab makes controls a document the
//! next tab loads (ADR 0058, D5 — the registry belongs to the browser process).
//!
//! Both sessions run real renderer processes. Neither tab can reach the other:
//! the only thing they share is the browser's registry, which is the point.

mod process_support;

use std::time::Duration;

use process_support::*;
use swiftforge_browser::{Session, SessionQuery, SessionValue};
use swiftforge_origin::service_worker::ServiceWorkerStore;

const REGISTER: &[u8] = b"<html><body><div style='height:40px'></div><script>\
navigator.serviceWorker.register('/sw.js', { scope: '/app/' });\
</script></body></html>";

const READ_CONTROLLER: &[u8] = b"<html><body><div style='height:40px'></div><script>\
window.controlled = navigator.serviceWorker.controller\
  ? navigator.serviceWorker.controller.scriptURL : 'uncontrolled';\
</script></body></html>";

fn text(session: &mut Session, expression: &str) -> String {
    match session
        .query(
            SessionQuery::EvalString(expression.to_string()),
            Duration::from_secs(5),
        )
        .expect("query")
    {
        SessionValue::Text(text) => text,
        other => panic!("expected text from {expression:?}, got {other:?}"),
    }
}

#[test]
fn a_registration_made_in_one_tab_controls_a_later_document() {
    let store = ServiceWorkerStore::new();

    let mut first = Session::spawn(command()).expect("first renderer");
    first.set_service_worker_store(store.clone());
    first
        .load("https://site.test/app/register.html", REGISTER)
        .expect("load the registering tab");
    wait_for_frame(&mut first);

    // The install completes as the document's next task, so the controller is
    // there after the first frame, not inside the script that registered.
    let mut state = String::new();
    for _ in 0..100 {
        state = text(
            &mut first,
            "navigator.serviceWorker.controller ? navigator.serviceWorker.controller.scriptURL : 'uncontrolled'",
        );
        if state != "uncontrolled" {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        state, "https://site.test/sw.js",
        "the tab that registered must be controlled by its own worker"
    );

    // A later document of the same origin, in another tab of the same browser.
    let mut later = Session::spawn(command()).expect("second renderer");
    later.set_service_worker_store(store.clone());
    later
        .load("https://site.test/app/later.html", READ_CONTROLLER)
        .expect("load the later tab");
    wait_for_frame(&mut later);
    assert_eq!(
        text(&mut later, "window.controlled"),
        "https://site.test/sw.js",
        "a later document of the same origin is controlled by the registration the first tab made"
    );
}
