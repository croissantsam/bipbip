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

    let body = session
        .query(
            SessionQuery::EvalString("window.text".into()),
            Duration::from_secs(5),
        )
        .unwrap();
    // The renderer has no network of its own; this text can only come from the
    // browser's answer to its brokered fetch.
    assert_eq!(body, SessionValue::Text("hello from the browser".into()));
    assert!(
        session.console().is_empty(),
        "the fetch path logged errors: {:?}",
        session.console()
    );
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


