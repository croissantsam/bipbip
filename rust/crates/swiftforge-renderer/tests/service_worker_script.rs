//! A service worker in a real renderer process: its script runs, its
//! `respondWith` answers the page's fetch with the network off, and the worker
//! outlives the document that registered it (ADR 0058, D1/D2/D6).
//!
//! The session runs a real renderer process. The renderer has no network — it
//! asks the browser for every byte — so the worker's script comes through the
//! browser's resource handler, the same path as any page request. The handler
//! answers only the worker's script; everything else is the network being off.
//! A body the page reads can therefore come from the worker alone, and the last
//! reload runs with the handler refusing every URL.

mod process_support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use process_support::*;
use swiftforge_browser::{ResourceReply, Session, SessionQuery, SessionValue};
use swiftforge_origin::service_worker::ServiceWorkerStore;

const SCRIPT: &str = "self.addEventListener('fetch', function (event) {\n\
                       var document = event.request.url.indexOf('/app/page.html') !== -1;\n\
                       event.respondWith(new Response(\n\
                         document ? '<html><body>offline copy</body></html>' : 'from the worker',\n\
                         { status: 200, headers: { 'content-type': 'text/html' } }));\n\
                     });";

/// Registers the worker. The page is handed to the renderer, not fetched.
const REGISTER_PAGE: &[u8] = b"<html><body><div style='height:40px'></div><script>\
navigator.serviceWorker.register('/sw.js');\
</script></body></html>";

/// Asks for a controlled URL and records the body in `window.body`.
const FETCH_PAGE: &str = "<html><body><div style='height:40px'></div><script>\
window.body = 'pending';\
fetch('/app/data.txt').then(function (r) { return r.text(); })\
  .then(function (t) { window.body = t; },\
        function (e) { window.body = 'rejected: ' + e; });\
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

/// The worker controls the page once its registration is activated: the
/// browser's registry answers, and the realm starts on the first request.
fn wait_for_controller(session: &mut Session, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let state = text(
            session,
            "navigator.serviceWorker.controller ? navigator.serviceWorker.controller.scriptURL : 'uncontrolled'",
        );
        if state == expected {
            return;
        }
        session.pump(Duration::from_millis(20)).expect("pump");
    }
    panic!(
        "the page was never controlled by {expected}; console = {:?}",
        session.console()
    );
}

#[test]
fn a_renderer_page_registers_a_worker_and_its_fetch_is_answered_with_the_network_off() {
    let page_url = "https://site.test/app/page.html";
    let script_url = "https://site.test/sw.js";

    let mut session = Session::spawn(command()).expect("renderer");
    session.set_service_worker_store(ServiceWorkerStore::new());
    // The page's own network: only the worker's script exists, and a flag can
    // turn even that off. No page request can ever get a body from here.
    let seen = Arc::new(Mutex::new(Vec::new()));
    let offline = Arc::new(AtomicBool::new(false));
    let recorded = seen.clone();
    let off = offline.clone();
    session.set_resource_handler(Box::new(move |request| {
        recorded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(request.url.clone());
        if !off.load(Ordering::Relaxed) && request.url.ends_with("/sw.js") {
            Ok(ResourceReply::new(
                "text/javascript",
                SCRIPT.as_bytes().to_vec(),
            ))
        } else {
            Err("the network is off".to_string())
        }
    }));

    session
        .load(page_url, REGISTER_PAGE)
        .expect("load the registering page");
    wait_for_frame(&mut session);
    wait_for_controller(&mut session, script_url);

    // A navigation of the same tab: the new document does not register. The
    // worker starts here, on the request it must answer.
    session
        .load(page_url, FETCH_PAGE.as_bytes())
        .expect("reload with the fetch");
    wait_for_frame(&mut session);
    assert_eq!(
        wait_for_text(&mut session, "window.body", "the worker's answer"),
        "from the worker",
        "the worker's respondWith must answer the page: console = {:?}",
        session.console()
    );
    assert!(
        !seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|url| url.ends_with("/app/data.txt")),
        "a request the worker answered must never reach the browser's network: {:?}",
        seen.lock().unwrap_or_else(|e| e.into_inner())
    );

    // The exact ask the browser makes on a reload: the document's bytes, from
    // the worker, with no network involved.
    let (content_type, body) = session
        .service_worker_document("https://site.test/app/page.html")
        .expect("the running worker must answer its document");
    assert!(
        content_type.contains("text/html"),
        "the worker's content type must reach the browser: {content_type:?}"
    );
    assert!(
        String::from_utf8_lossy(&body).contains("offline copy"),
        "the worker's document bytes must reach the browser: {:?}",
        String::from_utf8_lossy(&body)
    );

    // Now the handler refuses every URL, the worker's script included: the
    // running worker is the only path left. The reload proves it outlives the
    // document that registered it.
    offline.store(true, Ordering::Relaxed);
    session
        .load(page_url, FETCH_PAGE.as_bytes())
        .expect("offline reload");
    wait_for_frame(&mut session);
    assert_eq!(
        wait_for_text(&mut session, "window.body", "the worker's offline answer"),
        "from the worker",
        "the worker outlives the document and answers with the network off: console = {:?}",
        session.console()
    );
    let (_, offline_document) = session
        .service_worker_document("https://site.test/app/page.html")
        .expect("the worker must still answer its document with the network off");
    assert!(
        String::from_utf8_lossy(&offline_document).contains("offline copy"),
        "the worker's document must survive the offline reload: {:?}",
        String::from_utf8_lossy(&offline_document)
    );
    let reached = seen.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert!(
        !reached.iter().any(|url| url.ends_with("/app/data.txt")),
        "with the network off, the page still reached nothing: {reached:?}"
    );
}
