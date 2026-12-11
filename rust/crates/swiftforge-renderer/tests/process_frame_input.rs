//! Keyboard and form input that crosses into an isolated frame.

mod process_support;

use process_support::*;

#[test]
fn a_key_goes_to_the_focused_frame() {
    use swiftforge_browser::{ResourceReply, SessionQuery, SessionValue};

    // The frame's control repaints its box on `input`: proof that the key
    // reached the frame's own document, not just a process.
    const FORM_DOC: &str = "<html><body style='margin:0'>\
         <input id='i' style='width:100px;height:20px'>\
         <div id='d' style='width:100px;height:60px;background-color:#00ff00'></div>\
         <script>\
           document.getElementById('i').addEventListener('input', function(){\
             document.getElementById('d').setAttribute('style',\
               'width:100px;height:60px;background-color:#0000ff');\
           });\
         </script></body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
        let url = req.url.clone();
        Ok((url.to_string(), ResourceReply::new("text/html", FORM_DOC)))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='https://frame.test/form.html' width='100' height='80'></iframe>\
              </body></html>",
        )
        .expect("load");
    wait_for(&mut session, |frame| green_pixels(frame) > 4000);

    // The click focuses the frame's control (and the frame, for the browser).
    session
        .query(
            SessionQuery::Click { x: 50.0, y: 10.0 },
            Duration::from_secs(10),
        )
        .expect("click");
    assert!(
        session.key("a", Duration::from_secs(10)),
        "the focused frame did not take the key"
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let painted = session
            .frame()
            .is_some_and(|frame| frame.pixel(50, 50) == Some([0, 0, 255, 255]));
        if painted {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the frame never saw the key (box still green)"
        );
        session.pump(Duration::from_millis(20)).expect("pump");
    }
    // The page outside the frame did not take it.
    assert_eq!(session.frame().expect("a frame").pixel(50, 120), Some([255, 255, 255, 255]));

    // A click outside the frame gives the keyboard back to the page, which has
    // no focused control: nobody takes the next key.
    session
        .query(
            SessionQuery::Click { x: 50.0, y: 140.0 },
            Duration::from_secs(10),
        )
        .expect("click outside");
    assert!(
        !session.key("b", Duration::from_secs(10)),
        "the page took a key it has no focused control for"
    );
}

#[test]
fn a_form_in_an_isolated_frame_is_submitted_through_the_browser() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::{ResourceReply, SessionQuery};

    // The frame's own document holds a one-button search form.
    const FORM_DOC: &str = "<html><body style='margin:0'>\
         <form action='/result.html'>\
           <div style='width:100px;height:20px'>\
             <input type='submit' style='width:100px;height:20px'></div>\
         </form>\
         <div style='width:100px;height:60px;background-color:#00ff00'></div>\
         </body></html>";
    const RED_DOC: &str = "<html><body style='margin:0'>\
         <div style='width:100px;height:60px;background-color:#ff0000'></div>\
         </body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    let frame_loads: Rc<RefCell<Vec<String>>> = Rc::default();
    let loaded = frame_loads.clone();
    session.set_frame_loader(Box::new(move |req: &swiftforge_browser::FrameRequest| {
        let url = req.url.clone();
        loaded.borrow_mut().push(url.to_string());
        let doc = if url.ends_with("/result.html") {
            RED_DOC
        } else {
            FORM_DOC
        };
        Ok((url.to_string(), ResourceReply::new("text/html", doc)))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='https://frame.test/form.html' width='100' height='80'></iframe>\
              </body></html>",
        )
        .expect("load");
    wait_for(&mut session, |frame| green_pixels(frame) > 4000);

    // The click lands on the frame's submit button; the submit is the frame's.
    session
        .query(
            SessionQuery::Click { x: 50.0, y: 10.0 },
            Duration::from_secs(10),
        )
        .expect("click");

    let frame = wait_for(&mut session, |frame| {
        frame.pixel(50, 30) == Some([255, 0, 0, 255])
    });
    assert_eq!(
        frame.pixel(50, 130),
        Some([255, 255, 255, 255]),
        "the button submitted the page instead of its frame"
    );
    assert_eq!(
        frame_loads.borrow().as_slice(),
        ["https://frame.test/form.html", "https://frame.test/result.html"],
        "the browser must fetch what the frame's form asks for"
    );
    assert_eq!(session.child_frame_count(), 1, "the frame restarted");
    assert_eq!(
        session.committed_url(),
        Some("https://site.test/"),
        "the frame's form moved the tab"
    );
}

#[test]
fn a_post_form_in_an_isolated_frame_sends_its_body_through_the_browser() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use swiftforge_browser::{ResourceReply, SessionQuery};

    // The frame's form has a named field, so its POST carries a body.
    const FORM_DOC: &str = "<html><body style='margin:0'>\
         <form action='/result.html' method='post'>\
           <div style='width:100px;height:20px'>\
             <input type='submit' name='go' value='send'\
               style='width:100px;height:20px'></div>\
         </form>\
         <div style='width:100px;height:60px;background-color:#00ff00'></div>\
         </body></html>";
    const RED_DOC: &str = "<html><body style='margin:0'>\
         <div style='width:100px;height:60px;background-color:#ff0000'></div>\
         </body></html>";

    let mut session = Session::spawn(command()).expect("spawn renderer");
    // (url, method, body) as the browser asked for them.
    let requests: Rc<RefCell<Vec<(String, String, Option<String>)>>> = Rc::default();
    let seen = requests.clone();
    session.set_frame_loader(Box::new(move |req| {
        seen.borrow_mut().push((
            req.url.clone(),
            format!("{:?}", req.method),
            req.body.clone(),
        ));
        let doc = if req.url.ends_with("/result.html") {
            RED_DOC
        } else {
            FORM_DOC
        };
        Ok((req.url.clone(), ResourceReply::new("text/html", doc)))
    }));

    session
        .load(
            "https://site.test/",
            b"<html><body style='margin:0'>\
              <iframe src='https://frame.test/form.html' width='100' height='80'></iframe>\
              </body></html>",
        )
        .expect("load");
    wait_for(&mut session, |frame| green_pixels(frame) > 4000);

    session
        .query(
            SessionQuery::Click { x: 50.0, y: 10.0 },
            Duration::from_secs(10),
        )
        .expect("click");

    wait_for(&mut session, |frame| {
        frame.pixel(50, 30) == Some([255, 0, 0, 255])
    });
    assert_eq!(
        requests.borrow().as_slice(),
        [
            ("https://frame.test/form.html".to_string(), "Get".to_string(), None),
            (
                "https://frame.test/result.html".to_string(),
                "Post".to_string(),
                Some("go=send".to_string())
            ),
        ],
        "the browser must fetch the frame's form as a POST with its body"
    );
    assert_eq!(session.child_frame_count(), 1, "the frame restarted");
}

