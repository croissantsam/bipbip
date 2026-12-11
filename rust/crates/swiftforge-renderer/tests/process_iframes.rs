//! Same-site iframes fetched through the browser and painted by the renderer.

mod process_support;

use process_support::*;

#[test]
fn an_iframe_document_is_fetched_through_the_browser_and_painted() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::ResourceReply;

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let recorded = seen.clone();
    session.set_resource_handler(Box::new(move |request| {
        recorded.borrow_mut().push(request.url.clone());
        if request.url.ends_with("/frame.html") {
            Ok(ResourceReply::new(
                "text/html",
                b"<html><body style='margin:0'>\
                  <div style='width:100px;height:60px;background-color:#00ff00'></div>\
                  </body></html>"
                    .to_vec(),
            ))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='/frame.html' width='100' height='60'></iframe>\
              </body></html>",
        )
        .expect("load");
    let frame = wait_for_frame(&mut session);

    // The frame document came from the browser: the renderer has no network of
    // its own, so this is the only way it could have been loaded.
    let seen = seen.borrow().clone();
    assert!(
        seen.iter().any(|url| url == "https://site.test/frame.html"),
        "the frame document was never requested from the browser: {seen:?}"
    );

    let green = frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[1] > 200 && p[0] < 60 && p[2] < 60)
        .count();
    assert!(
        green > 5000,
        "the browser-supplied frame document did not paint: {green} px"
    );
    // A same-site frame is this document's own: no child process.
    assert!(session.child_pids().is_empty(), "a same-site frame was isolated");
    // Clipped to the 100x60 box: everything below it is the parent's white.
    let below = (70 * 200 + 50) * 4;
    assert_eq!(
        &frame.rgba[below..below + 4],
        &[255, 255, 255, 255],
        "the frame content painted outside its box"
    );
}

#[test]
fn a_click_inside_a_frame_repaints_through_the_renderer() {
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.set_resource_handler(Box::new(|request| {
        if request.url.ends_with("/frame.html") {
            Ok(ResourceReply::new(
                "text/html",
                b"<html><body style='margin:0'>\
                  <div id='b' style='width:100px;height:60px;background-color:#ff0000'></div>\
                  <script>document.getElementById('b').addEventListener('click', function () {\
                    document.getElementById('b').style.backgroundColor = '#00ff00';\
                  });</script></body></html>"
                    .to_vec(),
            ))
        } else {
            Err(format!("no route for {}", request.url))
        }
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='/frame.html' width='100' height='60'></iframe>\
              </body></html>",
        )
        .expect("load");
    let before = wait_for_frame(&mut session);
    let red = before
        .rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count();
    assert!(red > 4000, "the frame starts red: {red} px");

    // The click is inside the frame, so it belongs to the frame's document and
    // the top document must not navigate.
    let value = session
        .query(
            SessionQuery::Click { x: 20.0, y: 20.0 },
            Duration::from_secs(10),
        )
        .expect("click");
    assert_eq!(
        value,
        SessionValue::Null,
        "a click inside a frame must not navigate the top document"
    );

    let after = wait_for_frame(&mut session);
    let green = after
        .rgba
        .chunks_exact(4)
        .filter(|p| p[1] > 200 && p[0] < 60 && p[2] < 60)
        .count();
    assert!(
        green > 4000,
        "the frame's click handler did not reach the shell: {green} green px"
    );
}

