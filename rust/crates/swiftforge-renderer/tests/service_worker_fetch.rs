//! A controlled request is answered before the network, and a worker that never
//! answers gives the request back (ADR 0058, D6).
//!
//! The browser owns the registry (D5). These tests prove the broker's half of
//! D6: a request inside an activated registration's scope is offered to the
//! worker that controls it, the browser never waits for the answer, and at the
//! deadline the network takes over. The worker here is a test double: no worker
//! script runs yet (D1/D2).

mod process_support;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};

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
    fn start_fetch_event(&self, _id: u64, _origin: &Origin, url: &str) -> std::sync::mpsc::Receiver<FetchAnswer> {
        self.seen.borrow_mut().push(url.to_string());
        let (tx, rx) = channel();
        let _ = tx.send(FetchAnswer::Response {
            status: 200,
            content_type: "text/plain".to_string(),
            body: b"from the worker".to_vec(),
        });
        rx
    }
}

/// A worker that is asked and never answers, holding its sender open the way a
/// stuck worker does.
struct Silent {
    seen: Rc<RefCell<Vec<String>>>,
    keep: RefCell<Option<Sender<FetchAnswer>>>,
}

impl Silent {
    fn new(seen: Rc<RefCell<Vec<String>>>) -> Self {
        Silent {
            seen,
            keep: RefCell::new(None),
        }
    }
}

impl FetchInterceptor for Silent {
    fn start_fetch_event(&self, _id: u64, _origin: &Origin, url: &str) -> std::sync::mpsc::Receiver<FetchAnswer> {
        self.seen.borrow_mut().push(url.to_string());
        let (tx, rx) = channel();
        *self.keep.borrow_mut() = Some(tx);
        rx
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

/// Wait until `expression` reads something other than `undefined`.
fn wait_for_text(session: &mut Session, expression: &str, what: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let value = text(session, expression);
        if value != "undefined" {
            return value;
        }
        session.pump(Duration::from_millis(20)).expect("pump");
    }
    panic!("{what} never happened; console = {:?}", session.console());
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

fn network_recorder() -> (
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    Box<
        dyn Fn(&swiftforge_browser::ResourceRequest) -> Result<ResourceReply, String>
            + Send
            + Sync,
    >,
) {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = seen.clone();
    (
        seen,
        Box::new(move |request| {
            recorded.lock().unwrap().push(request.url.clone());
            Ok(ResourceReply::new(
                "text/plain",
                b"from the network".to_vec(),
            ))
        }),
    )
}

const PAGE: &[u8] = b"<html><body><div style='height:40px'></div><script>\
fetch('/app/data.txt').then(function (r) { return r.text(); })\
  .then(function (t) { window.body = t; });\
</script></body></html>";

#[test]
fn a_controlled_request_is_answered_by_its_worker() {
    let store = controlled_store();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (network, handler) = network_recorder();

    let mut session = Session::spawn(command()).expect("renderer");
    session.set_service_worker_store(store);
    session.set_fetch_interceptor(Rc::new(Cached { seen: seen.clone() }));
    session.set_resource_handler(handler);

    session
        .load("https://site.test/app/page.html", PAGE)
        .expect("load");
    wait_for_frame(&mut session);

    assert_eq!(
        wait_for_text(&mut session, "window.body", "the worker's answer"),
        "from the worker"
    );
    assert_eq!(
        *seen.borrow(),
        vec!["https://site.test/app/data.txt".to_string()],
        "the broker must offer the controlled request to its worker"
    );
    assert!(
        !network.lock().unwrap().iter().any(|url| url.ends_with("/data.txt")),
        "a request the worker answered must never reach the network: {:?}",
        network.lock().unwrap()
    );
}

#[test]
fn a_request_outside_the_scope_reaches_the_network() {
    let store = controlled_store();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (network, handler) = network_recorder();

    let mut session = Session::spawn(command()).expect("renderer");
    session.set_service_worker_store(store);
    session.set_fetch_interceptor(Rc::new(Cached { seen: seen.clone() }));
    session.set_resource_handler(handler);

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

    assert_eq!(
        wait_for_text(&mut session, "window.body", "the network's answer"),
        "from the network"
    );
    assert!(
        seen.borrow().is_empty(),
        "a request outside the scope must not reach the worker: {:?}",
        seen.borrow()
    );
    assert!(network
        .lock()
        .unwrap()
        .iter()
        .any(|url| url.ends_with("/outside/data.txt")));
}

/// A worker that never answers loses the request at the deadline: the network
/// answers, the page gets a real response, and the browser says so.
#[test]
fn a_worker_that_never_answers_gives_the_request_back_to_the_network() {
    let store = controlled_store();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (network, handler) = network_recorder();

    let mut session = Session::spawn(command()).expect("renderer");
    session.set_service_worker_store(store);
    session.set_fetch_interceptor(Rc::new(Silent::new(seen.clone())));
    session.set_fetch_deadline(Duration::from_millis(200));
    session.set_resource_handler(handler);

    session
        .load("https://site.test/app/page.html", PAGE)
        .expect("load");
    wait_for_frame(&mut session);

    assert_eq!(
        wait_for_text(&mut session, "window.body", "the fallback answer"),
        "from the network",
        "the request must reach the network when the worker misses its deadline"
    );
    assert_eq!(
        *seen.borrow(),
        vec!["https://site.test/app/data.txt".to_string()],
        "the worker was asked first"
    );
    assert!(
        network.lock().unwrap().iter().any(|url| url.ends_with("/app/data.txt")),
        "the network must answer after the deadline: {:?}",
        network.lock().unwrap()
    );
    assert!(
        session
            .console()
            .iter()
            .any(|(_, line)| line.contains("no answer for https://site.test/app/data.txt")),
        "the browser must name the request that missed its deadline: {:?}",
        session.console()
    );
}

/// The browser does not wait for a worker: with the default five-second
/// deadline and a silent worker, every pump returns at once and the request is
/// still the worker's long after.
#[test]
fn the_browser_does_not_wait_for_a_worker_that_never_answers() {
    let store = controlled_store();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (network, handler) = network_recorder();

    let mut session = Session::spawn(command()).expect("renderer");
    session.set_service_worker_store(store);
    session.set_fetch_interceptor(Rc::new(Silent::new(seen.clone())));
    session.set_resource_handler(handler);
    // The default deadline is five seconds; nothing here shortens it.

    session
        .load("https://site.test/app/page.html", PAGE)
        .expect("load");

    // Pump until the page's request reaches the worker, then keep pumping
    // while it stays silent. A loop that waited on the worker would spend the
    // whole deadline inside one call.
    let mut slowest = Duration::ZERO;
    let started = Instant::now();
    while seen.borrow().is_empty() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the page's request never reached the worker"
        );
        let one = Instant::now();
        session.pump(Duration::from_millis(20)).expect("pump");
        slowest = slowest.max(one.elapsed());
    }
    let asked = Instant::now();
    while asked.elapsed() < Duration::from_millis(300) {
        let one = Instant::now();
        session.pump(Duration::from_millis(20)).expect("pump");
        slowest = slowest.max(one.elapsed());
    }
    assert!(
        slowest < Duration::from_millis(400),
        "a pump must not wait on a worker: the slowest took {slowest:?}"
    );
    assert_eq!(
        *seen.borrow(),
        vec!["https://site.test/app/data.txt".to_string()],
        "the worker was asked"
    );
    assert!(
        network.lock().unwrap().is_empty(),
        "the request is still the worker's, well before its deadline: {:?}",
        network.lock().unwrap()
    );
}
