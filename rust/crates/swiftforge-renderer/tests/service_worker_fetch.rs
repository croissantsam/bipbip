//! A controlled request is answered before the network (ADR 0058, D6).
//!
//! The browser owns the registry (D5). This test proves the broker's half of
//! D6: a request inside an activated registration's scope is offered to the
//! worker that controls it, and the network is only reached when no worker
//! answers. The worker here is a test double: no worker script runs yet (D1/D2).

mod process_support;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use process_support::*;
use swiftforge_browser::service_workers::{FetchAnswer, FetchInterceptor};
use swiftforge_browser::{ResourceReply, Session, SessionQuery, SessionValue};
use swiftforge_origin::service_worker::{ServiceWorkerStore, WorkerState};
use swiftforge_origin::Origin;

/// A worker that answers every controlled request from its own cache.
struct Cached {
    seen: Rc<RefCell<Vec<String>>>,
}

impl FetchInterceptor for Cached {
    fn fetch_event(&self, _origin: &Origin, url: &str) -> FetchAnswer {
        self.seen.borrow_mut().push(url.to_string());
        FetchAnswer::Response {
            status: 200,
            content_type: "text/plain".to_string(),
            body: b"from the worker".to_vec(),
        }
    }
}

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

/// A registry with one activated worker for `https://site.test/app/`.
fn controlled_store() -> std::sync::Arc<ServiceWorkerStore> {
    let store = ServiceWorkerStore::new();
    let origin = Origin::from_page_url("https://site.test/app/page.html");
    store
        .register(
            &origin,
            "https://site.test/sw.js",
            Some("https://site.test/app/"),
        )
        .expect("the registration is inside the script's directory");
    store.advance(&origin, WorkerState::Activated);
    store
}

const PAGE: &[u8] = b"<html><body><div style='height:40px'></div><script>\
fetch('/app/data.txt').then(function (r) { return r.text(); })\
  .then(function (t) { window.body = t; });\
</script></body></html>";

#[test]
fn a_controlled_request_is_answered_by_its_worker() {
    let store = controlled_store();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let network = Rc::new(RefCell::new(Vec::new()));

    let mut session = Session::spawn(command()).expect("renderer");
    session.set_service_worker_store(store);
    session.set_fetch_interceptor(Rc::new(Cached { seen: seen.clone() }));
    let recorded = network.clone();
    session.set_resource_handler(Box::new(move |request| {
        recorded.borrow_mut().push(request.url.clone());
        Ok(ResourceReply::new("text/plain", b"from the network".to_vec()))
    }));

    session
        .load("https://site.test/app/page.html", PAGE)
        .expect("load");
    wait_for_frame(&mut session);

    assert_eq!(
        text(&mut session, "window.body"),
        "from the worker",
        "the worker's answer must reach the page"
    );
    assert_eq!(
        *seen.borrow(),
        vec!["https://site.test/app/data.txt".to_string()],
        "the broker must offer the controlled request to its worker"
    );
    assert!(
        !network.borrow().iter().any(|url| url.ends_with("/data.txt")),
        "a request the worker answered must never reach the network: {:?}",
        network.borrow()
    );
}

#[test]
fn a_request_outside_the_scope_reaches_the_network() {
    let store = controlled_store();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let network = Rc::new(RefCell::new(Vec::new()));

    let mut session = Session::spawn(command()).expect("renderer");
    session.set_service_worker_store(store);
    session.set_fetch_interceptor(Rc::new(Cached { seen: seen.clone() }));
    let recorded = network.clone();
    session.set_resource_handler(Box::new(move |request| {
        recorded.borrow_mut().push(request.url.clone());
        Ok(ResourceReply::new("text/plain", b"from the network".to_vec()))
    }));

    session
        .load(
            "https://site.test/app/page.html",
            b"<html><body><div style='height:40px'></div><script>\
              fetch('/outside/data.txt').then(function (r) { return r.text(); })\
                .then(function (t) { window.body = t; });\
              </script></body></html>",
        )
        .expect("load");
    wait_for_frame(&mut session);

    assert_eq!(text(&mut session, "window.body"), "from the network");
    assert!(
        seen.borrow().is_empty(),
        "a request outside the scope must not reach the worker: {:?}",
        seen.borrow()
    );
}
