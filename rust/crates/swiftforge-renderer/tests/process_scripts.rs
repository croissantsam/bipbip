//! Scripts, fetches and modules run inside the renderer process.

mod process_support;

use process_support::*;

#[test]
fn scripts_run_in_the_renderer() {
    use std::sync::{Arc, Mutex};
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let recorded = seen.clone();
    session.set_resource_handler(Box::new(move |request| {
        recorded.lock().unwrap().push(request.url.clone());
        if request.url.ends_with("/app.js") {
            Ok(ResourceReply::new(
                "text/javascript",
                b"window.n = 1; document.body.style.backgroundColor = '#00ff00';".to_vec(),
            ))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    // External script first, inline second: the order the document declares.
    session
        .load(
            "https://site.test/",
            b"<html><body><div style='height:120px'></div>\
              <script src='/app.js'></script>\
              <script>window.n = window.n + 1;</script></body></html>",
        )
        .expect("load");

    let frame = wait_for_frame(&mut session);
    assert!(
        seen.lock().unwrap().iter().any(|u| u == "https://site.test/app.js"),
        "the renderer never asked for the external script: {:?}",
        seen.lock().unwrap()
    );
    assert_eq!(
        session
            .query(SessionQuery::EvalNumber("window.n".into()), Duration::from_secs(5))
            .unwrap(),
        SessionValue::Number(2.0),
        "external then inline script should leave window.n == 2"
    );
    let green = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[1] > 150 && p[0] < 90 && p[2] < 90)
        .count();
    assert!(
        green > 1000,
        "the browser-supplied script should have painted the page green, got {green} px"
    );
}

#[test]
fn script_fetch_goes_through_the_browser() {
    use std::sync::{Arc, Mutex};
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let recorded = seen.clone();
    session.set_resource_handler(Box::new(move |request| {
        recorded
            .lock()
            .unwrap()
            .push((request.url.clone(), format!("{:?}", request.kind)));
        if request.url.ends_with("/data.txt") {
            Ok(ResourceReply::new(
                "text/plain",
                b"hello from the browser".to_vec(),
            ))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body><div style='height:40px'></div><script>\
              window.text = 'pending';\
              fetch('/data.txt').then(function (r) { return r.text(); })\
                .then(function (t) { window.text = t; });\
              </script></body></html>",
        )
        .expect("load");
    wait_for_frame(&mut session);

    let seen = seen.lock().unwrap();
    assert!(
        seen.iter().any(|(url, kind)| url == "https://site.test/data.txt" && kind != "Document"),
        "the renderer never asked the browser for /data.txt: {seen:?}"
    );
    drop(seen);

    // A `fetch` settles at a later task now (ADR 0056, step 2), so the answer
    // reaches the page after a pump, not inside the call.
    let deadline = Instant::now() + Duration::from_secs(10);
    let body = loop {
        let _ = session.pump(Duration::from_millis(50));
        let body = session
            .query(
                SessionQuery::EvalString("window.text".into()),
                Duration::from_secs(5),
            )
            .unwrap();
        if body == SessionValue::Text("hello from the browser".into()) {
            break body;
        }
        assert!(Instant::now() < deadline, "the answer never arrived: {body:?}");
    };
    // The renderer has no network of its own; this text can only come from the
    // browser's answer to its brokered fetch.
    assert_eq!(body, SessionValue::Text("hello from the browser".into()));
    assert!(
        session.console().is_empty(),
        "the fetch path logged errors: {:?}",
        session.console()
    );
}

/// A script's `fetch` does not hold the renderer's script (ADR 0056, step 2):
/// the statement after it has run while the browser still holds the answer.
#[test]
fn a_script_fetch_does_not_hold_the_script() {
    use std::sync::{Arc, Condvar, Mutex};
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    let mut session = Session::spawn(command()).expect("spawn renderer");
    // The browser holds the answer until the test lets it go, so "before" and
    // "after" are a fact of the test, not a duration.
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let handler_gate = gate.clone();
    session.set_resource_handler(Box::new(move |request| {
        if request.url.ends_with("/slow.txt") {
            let (lock, ready) = &*handler_gate;
            let mut open = lock.lock().expect("the gate");
            while !*open {
                open = ready.wait(open).expect("the gate");
            }
            Ok(ResourceReply::new("text/plain", b"answer".to_vec()))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body><div style='height:40px'></div><script>\
              window.trace = '';\
              fetch('/slow.txt').then(function (r) { return r.text(); })\
                .then(function () { window.trace += 'answer'; });\
              window.trace += 'after';\
              </script></body></html>",
        )
        .expect("load");

    // The browser has not answered yet: the script still reached its next line.
    assert_eq!(
        session
            .query(
                SessionQuery::EvalString("window.trace".into()),
                Duration::from_secs(5)
            )
            .unwrap(),
        SessionValue::Text("after".into()),
        "the renderer's script waited for the fetch answer"
    );

    // Let the answer through: it settles the promise at a later task.
    {
        let (lock, ready) = &*gate;
        *lock.lock().expect("the gate") = true;
        ready.notify_all();
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let _ = session.pump(Duration::from_millis(50));
        let trace = session
            .query(
                SessionQuery::EvalString("window.trace".into()),
                Duration::from_secs(5),
            )
            .unwrap();
        if trace == SessionValue::Text("afteranswer".into()) {
            break;
        }
        assert!(Instant::now() < deadline, "the answer never arrived: {trace:?}");
    }
}

#[test]
fn module_scripts_load_through_the_browser() {
    use std::sync::{Arc, Mutex};
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let recorded = seen.clone();
    session.set_resource_handler(Box::new(move |request| {
        recorded.lock().unwrap().push(request.url.clone());
        if request.url.ends_with("/app.mjs") {
            Ok(ResourceReply::new(
                "text/javascript",
                b"import './dep.mjs';\nwindow.m = 'ok';".to_vec(),
            ))
        } else if request.url.ends_with("/dep.mjs") {
            Ok(ResourceReply::new(
                "text/javascript",
                b"window.dep = 'yes';".to_vec(),
            ))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body><div style='height:40px'></div>\
              <script type='module' src='/app.mjs'></script></body></html>",
        )
        .expect("load");
    wait_for_frame(&mut session);

    let seen = seen.lock().unwrap().clone();
    assert!(
        seen.iter().any(|u| u == "https://site.test/app.mjs"),
        "the entry module was never requested: {seen:?}"
    );
    assert!(
        seen.iter().any(|u| u == "https://site.test/dep.mjs"),
        "the imported module was never requested: {seen:?}"
    );

    // Both modules ran: the entry set `m`, the module it imports set `dep`.
    assert_eq!(
        session
            .query(SessionQuery::EvalString("window.m".into()), Duration::from_secs(5))
            .unwrap(),
        SessionValue::Text("ok".into())
    );
    assert_eq!(
        session
            .query(SessionQuery::EvalString("window.dep".into()), Duration::from_secs(5))
            .unwrap(),
        SessionValue::Text("yes".into())
    );
    assert!(
        session.console().is_empty(),
        "module loading logged errors: {:?}",
        session.console()
    );
}

/// A module's own imports are one batch: the renderer sends the whole level
/// before it reads any answer, so two slow imports are on the wire at once.
#[test]
fn module_imports_load_at_the_same_time() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let live = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let (handler_live, handler_peak) = (live.clone(), peak.clone());
    session.set_resource_handler(Box::new(move |request| {
        let slow = request.url.ends_with("/one.mjs") || request.url.ends_with("/two.mjs");
        if slow {
            let now = handler_live.fetch_add(1, Ordering::SeqCst) + 1;
            handler_peak.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(250));
            handler_live.fetch_sub(1, Ordering::SeqCst);
        }
        if request.url.ends_with("/main.mjs") {
            Ok(ResourceReply::new(
                "text/javascript",
                b"import './one.mjs'; import './two.mjs'; window.m = 'ok';".to_vec(),
            ))
        } else if request.url.ends_with("/one.mjs") {
            Ok(ResourceReply::new(
                "text/javascript",
                b"window.one = 'yes';".to_vec(),
            ))
        } else if request.url.ends_with("/two.mjs") {
            Ok(ResourceReply::new(
                "text/javascript",
                b"window.two = 'yes';".to_vec(),
            ))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body><div style='height:40px'></div>\
              <script type='module' src='/main.mjs'></script></body></html>",
        )
        .expect("load");
    wait_for_frame(&mut session);

    assert!(
        peak.load(Ordering::SeqCst) >= 2,
        "the two imports of one module went out one at a time (peak {})",
        peak.load(Ordering::SeqCst)
    );
    for (name, want) in [("window.m", "ok"), ("window.one", "yes"), ("window.two", "yes")] {
        assert_eq!(
            session
                .query(
                    SessionQuery::EvalString(name.into()),
                    Duration::from_secs(5)
                )
                .unwrap(),
            SessionValue::Text(want.into()),
            "{name} after the batched imports"
        );
    }
    assert!(
        session.console().is_empty(),
        "batched module loading logged errors: {:?}",
        session.console()
    );
}
